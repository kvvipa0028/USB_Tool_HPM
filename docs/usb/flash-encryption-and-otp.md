# Flash 一机一密与防移植方案及量产 OTP 锁死操作手册（HPM6360 / HPM6260）

> [!CAUTION]
> **日常 HPM6300EVK / 调试板严禁烧录 OTP 熔丝！**
> OTP 熔丝（One-Time Programmable）为**单向永久不可逆**操作（比特只能从 `0` 烧成 `1`，无法擦除）。
> 本文档分为**阶段 1（零 OTP 一机一密）**与**阶段 2（量产 OTP 锁死）**两步：日常开发与 EVK 实板验证请只使用阶段 1；仅在独立签名私钥、独立烧录治具和金样板全流程复验通过后，才可在量产产线上执行阶段 2。

---

## 一、阶段 1：零 OTP 一机一密与防移植方案（当前已落地固件）

### 1.1 整体架构

```mermaid
flowchart LR
  Host["上位机 / 产线 (.ubtfw 通用签名包)"] -->|"USB 0x61..0x64 (Ed25519 验签)"| BL["Bootloader (0x0000_0000)"]
  HW["芯片硬件秘密源<br/>OTP UID/UUID (只读) + KEYM/SDP"] -->|"设备端本地 KDF"| Keys["(dek_a, dek_staging)"]
  BL -->|"AES-128-CTR (dek_staging, slot_b_nonce)"| SlotB["Slot B (0x0014_0000) 密文暂存"]
  BL -->|"备份密文拷贝 + slot_c_nonce"| SlotC["Slot C (0x0024_0000) 密文备份"]
  BL -->|"读擦除扇区 EXIP 密钥流 ⊕ 明文"| SlotA["Slot A (0x0004_0000) EXIP 密文"]
  SlotA -->|"XPI0 EXIP Region 0 硬件实时解密执行"| CPU["RISC-V 核心运行 App"]
  Keys -->|"SHA-256 截断 16B"| Meta["Ping-Pong Meta v2 (128B)<br/>device_binding_tag + nonces"]
```

核心目标：**同一份通用 `.ubtfw` 签名升级包可以发往任意同型号设备；但一经写入 Flash，全片 Slot A / Slot B / Slot C 均为与本颗芯片硬件绑定的 AES-128-CTR 密文。**

### 1.2 密钥派生（不依赖 OTP 烧录，只读 + 硬件混淆）

位于 [`firmware/boards/common/boot_board.c`](../../firmware/boards/common/boot_board.c) 的 `boot_hw_derive_device_keys()` 在每次冷启动或进入 Bootloader 时动态派生两把 128-bit 密钥（**永不以明文或持久态写入 Flash**）：

1. **只读片内唯一标识**：读取出厂固化的 16 B `UID`（`OTP[8..11]`）与 16 B `UUID`（`OTP[88..91]`）。
2. **KEYM + SDP 硬件密钥混淆器**：
   - 将固定域分离种子顺序写入 `HPM_KEYM->SOFTMKEY[0..7]`。
   - 配置 `KEYM->NSC_KEY_CTL`（优先选择 `KEY_SEL=5`，即在烧录了 `OTP_TABLE_MASTER_KEY_OFFSET` 时自动混入硬件 `MASTER_KEY` 与芯片级混淆后的 `SOFTMKEY`；未烧录 OTP 时自动回退 `KEY_SEL=4` 纯混淆 `SOFTMKEY`，且保持 `SMK_SEL=0` 开启芯片唯一混淆）。
   - 若会话密钥有效（`SK_VAL=1`），使用 `SDP`（`key_idx = 0x20`, `kman_sk0[127:0]`）对片内探针块加密得到 `hw_mac[16]`（并置位 `UBT_ENC_FLAG_HW_KEYM`）。
3. **KDF 派生两把独立密钥**：
   - `SHA-256("UBT_DEK_V1" || target_id || uid[16] || uuid[16] || hw_mac[16] || "EXIP_SLOT_KEY")`
   - 前 16 B → `dek_a`（专用于 `Slot A` XPI0 EXIP 硬件实时解密）
   - 后 16 B → `dek_staging`（专用于 `Slot B / Slot C` 软件流式 AES-128-CTR 加密存储）

### 1.3 零猜测 EXIP 密钥流写入与防掉电恢复

不同批次芯片手册对 `exip_region_param_t` 中 `ctr[8]` 与地址计数器字节序的定义易有歧义。为做到 **100% 与硅片硬件执行解密完全一致**，写入 `Slot A` 时按 4 KiB 扇区执行：

1. 擦除目标扇区 `Slot A + off`（NOR Flash 全为 `0xFF`）；
2. 在不访问 Flash `.rodata` 的纯 `ATTR_RAMFUNC` 函数 `boot_hw_exip_keystream_sector()` 中：关闭全局中断 → 配置 `XPI0 EXIP Region 0`（起始 `0x8004_0000`，`dek_a`，`slot_a_nonce`）→ 通过 AHB XIP 地址直接读取该擦除扇区（硬件自动输出 `0xFF ^ Keystream`）→ 立即关闭 EXIP 与刷新 L1 D/I-Cache → 恢复中断 → 逐字节异或 `0xFF` 得到精确 `Keystream`；
3. 从加密的 `Slot B`（或回滚时的 `Slot C`）逐扇区流式解密得到明文并立即与 `Keystream` 异或写入 `Slot A`，随后清空临时缓冲并用开启 EXIP 后的硬件解密校验 `HPM!` 幻数与全量 `SHA-256`。

> [!NOTE]
> 当 `Slot A App` 正在 EXIP 实时解密模式下运行时（`USB_I2C_BOOT_MODE == 2`），例如通过 USB 下发 `CMD_BOOT_CONFIRM` 擦写 Meta 扇区，`boot_proto_init()` 启动阶段已把当前 `s_active_exip` 参数缓存在 RAM。每次 XPI Flash 擦写或配置返回 Flash 执行前，`boot_board.c` 中的 `ATTR_RAMFUNC` 会自动重新应用 `s_active_exip` 并刷新缓存，避免取指断链。

### 1.4 防移植拦截机制与安全边界

- **移植 Flash 立即拒启**：若将已烧录的 W25Q128 拆焊至另一颗 HPM6360/HPM6260，或使用编程器整片克隆到另一台设备：
  - 目标芯片派生的 `dek_a'` ≠ 原芯片 `dek_a`；
  - `boot_engine_startup()` 验证 Meta v2 的 `device_binding_tag`（16 B）直接失败 → 置位 `binding_mismatch`，关闭 EXIP，停留 Bootloader，并在 `CMD_BOOT_INFO` 的 `last_error` 上报 `25 (binding_mismatch)`；
  - 即使攻击者逆向伪造了目标板的 `device_binding_tag`，硬件 EXIP 用 `dek_a'` 解密 `Slot A` 及软件用 `dek_staging'` 解密 `Slot C` 均会得到随机乱码，`HPM!` / `Ed25519` / `SHA-256` 校验依然失败并停留在 Bootloader；
  - 正主设备可通过 USB 重新下发合法签名 `.ubtfw`（`CMD_BOOT_BEGIN`），Bootloader 会用本机密钥重新加密落盘并恢复正常运行。
- **阶段 1 边界（未烧录 OTP 时）**：有效防止**外置 Flash 拆焊移植、Flash 编程器整片抄板、离线读取 Flash 获取 App 明文**；但未关闭 JTAG 且 Bootloader 自身 (`0x0000_0000..0x0003_FFFF`) 仍为明文，因此商业量产最终防抄板需结合**阶段 2**。

---

## 二、EVK 实板验证步骤（零 OTP，安全可逆）

> [!IMPORTANT]
> 本仓库只保留零 OTP 的代码实测；执行实板 Flash/Bootloader 刷写前请先接入您的 `HPM6300EVK`（USB0 + 板载 FT2232 JTAG）。

1. **编译 Bootloader 与 Slot A 镜像**：
   ```sh
   tools/build_firmware.sh hpm6360 bootloader
   tools/build_firmware.sh hpm6360 slot
   # （HPM6260 替换为 hpm6260）
   ```
2. **擦除旧 Meta 并烧录新 Bootloader（JTAG / OpenOCD）**：
   ```sh
   # 建议先擦除旧 v1 Meta 扇区（0x8034_0000 范围 8 KiB），或直接由 v2 Bootloader 自动识别为空槽位
   tools/flash.sh --target hpm6360 firmware/bootloader/build-hpm6360/output/usb_i2c_bootloader_hpm6360.elf
   ```
3. **打包并经 USB 刷入 Slot A App**：
   ```sh
   host/target/release/usb-i2c boot pack --target hpm6360 \
     --input firmware/usb_i2c/build-hpm6360-slot/output/usb_i2c_hpm6360_slot.bin \
     --output /tmp/app_hpm6360.ubtfw --version 0.7.0 --seq 1 --dev-key
   host/target/release/usb-i2c boot flash /tmp/app_hpm6360.ubtfw --confirm
   host/target/release/usb-i2c boot info
   ```
   预期 `boot info` 返回 `flash_enc_mode: "per_device_exip_v1"`、`flash_enc_flags` 包含 `0x17`（SlotA+Staging+KEYM+EXIP_ACTIVE）与非零 8 字节 `binding_fingerprint_hex`。
4. **验证外置 Flash 为纯密文（OpenOCD 读裸片，不经过 EXIP）**：
   - 重启停留在 Bootloader（`usb-i2c boot reboot --to bootloader`），通过 OpenOCD 读取 `0x80040000`（Slot A）与 `0x80140100`（Slot B payload 起始）：首 4 字节**不应出现** `0x48504D21`（`HPM!`），应为高熵随机密文。
5. **实板防移植验证（如有第 2 块 EVK/目标板）**：
   - 将本板 Flash 内容完整读出并烧写到第 2 块板子的 `0x0000_0000..0x0034_2000`：第 2 块板子上电将停留在 Bootloader，`usb-i2c boot info` 报 `last_error: "binding_mismatch"`。

---

## 三、阶段 2：量产 OTP 锁死操作手册（仅产线量产使用）

当需要阻止攻击者通过 **JTAG 读内存** 或 **替换明文 Bootloader** 时，使用先楫官方量产工具 **`HPMicro Manufacturing Tool`（`hpm_mfg_tool`）** 在出货产线上永久启用以下硬件熔丝（HPM6360 与 HPM6260 的 OTP 字偏移完全一致，依据 SDK `hpm_otp_table.h`）：

| OTP 字索引 | 宏定义 | 长度 / 位数 | 量产用途 | 备注 |
| --- | --- | --- | --- | --- |
| `Word 80..87` | `OTP_TABLE_PUBLIC_KEY_HASH_OFFSET` | 256 bit | **BootROM 安全启动公钥哈希** | 仅允许签名的 Bootloader 从 Flash 启动 |
| `Word 96..99` | `OTP_TABLE_EXIP0_KEY_OFFSET` | 128 bit | **Bootloader 自身 EXIP0 KEK** | 使 `0x0000_0000` Bootloader 也密文存储在 Flash |
| `Word 112..119` | `OTP_TABLE_MASTER_KEY_OFFSET` | 256 bit | **硬件根密钥 (`MASTER_KEY`)** | 烧录后本固件 `boot_hw_derive_device_keys` 自动置 `OTP_MK` 并混入 `KEYM` |
| `Word 1` bit 17 / 16 | `DEBUG_DISABLE` / `JTAG_DISABLE` | 2 bit | **关闭外部调试与 JTAG** | 切断通过 JTAG Dump SRAM 中运行明文与私钥的通道 |
| `Word 1` bit 0..3 / 28..31 | `LIFECYCLE_A` / `LIFECYCLE_B` | 8 bit | **芯片生命周期迁移** | 锁定为量产安全态（不可回退） |

### 量产产线标准作业流程（SOP）

1. **替换开发测试密钥（强制前置条件）**：
   - 离线生成生产级 **Ed25519 升级公钥**替换 `firmware/common/boot_image.c` 中的 `UBT_DEV_SIGN_PUBKEY`（私钥严禁入库或上产线服务器，仅由发布系统签名 `.ubtfw`）。
   - 在隔离硬件安全环境（HSM / 离线安全机）生成 BootROM 根签名私钥（ECC/RSA 按 `hpm_mfg_tool` 规范）并导出证书与签名后的加密 Bootloader 镜像（`EXIP` 覆盖 Bootloader 分区 `0x0000_0000..0x0003_FFFF`，勿覆盖 `0x0004_0000+` 的 App 槽位，否则两套 EXIP 区域会重叠）。
2. **金样板（Golden Sample）试烧 2 片验证**：
   - **Step A（先不关 JTAG）**：用 `hpm_mfg_tool` 烧录每颗芯片随机生成的 `MASTER_KEY`（Word 112..119）、`EXIP0_KEY`（Word 96..99）和 `PUBLIC_KEY_HASH`（Word 80..87），以及签过名+加密的 Bootloader。
   - **Step B**：上电验证 BootROM 成功解密并验签拉起 Bootloader；经 USB 刷入 `.ubtfw`，确认 `usb-i2c boot info` 显示 `flash_enc_flags` 同时亮起 `HW_KEYM (0x04)` + `OTP_MK (0x08)` + `EXIP_ACTIVE (0x10)` 且 `otp_security_flags` 包含 `0x03`。
   - **Step C**：确认全业务（I2C / SPI / PWM / GPIO / UART / 升级回滚）均正常后，再在另外一片测试片上验证烧写 `JTAG_DISABLE` / `DEBUG_DISABLE` 与 `LIFECYCLE` 封锁，确认 JTAG 已不可连且 USB 业务与后续 USB Bootloader `.ubtfw` 升级仍完全正常。
3. **批量量产注意事项**：
   - **严禁在日常开发板（EVK）或返修测试板上运行上述烧录 OTP 的工具脚本**。
   - Bootloader 区的 `EXIP0`（BootROM 配置，Region 0 或 Region 1）若占用 Region 0，需在量产接入前确认 BootROM 启动后是否开放空余 EXIP Region（如 Region 1）给 Slot A，或将 Bootloader 常驻 ILM（当前 HPM6360/6260 Bootloader 仅 ~112 KB Flash、3 KB ILM，或放开 Region 1 `0x8004_0000`）。本阶段 1 默认使用 **Region 0 (`0x8004_0000`)**，与零 OTP Bootloader 完美配合。
