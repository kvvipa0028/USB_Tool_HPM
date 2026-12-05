# 本机 USB Bootloader 签名升级与自动回滚原型（HPM6360 / HPM6260）

> [!IMPORTANT]
> **严禁烧录 HPM6360 OTP / eFuse**：本原型全程不写入芯片任何 OTP 或安全启动熔丝，Chip UID 仅以只读方式读取用于序列号与设备身份标识；量产锁定方案需在独立签名钥匙与安全硬件上离线评估。

> [!WARNING]
> 代码内附带的测试密钥对（Seed `"USB_I2C_DEV_TEST_SIGNING_KEY_V1\0"`，公钥 `f13b045b87fbf96cfc3b9cb288089b98a850ed8f78e4fb81ebe6ad06cdb9e2ad`）**仅用于开发台架原型验证**，严禁用于量产发布。

## 1. XPI0 QSPI NOR Flash 分区（16 MiB，4 KiB 扇区）

| 偏移范围 | 大小 | 用途 | 写入保护 |
| --- | --- | --- | --- |
| `0x0000_0000 .. 0x0003_FFFF` | 256 KiB | `firmware/bootloader`（USB DFU 引导程序） | 仅 JTAG/OpenOCD 烧录；USB/OTA 代码严格禁止擦写 `< 0x40000` |
| `0x0004_0000 .. 0x0013_FFFF` | 1 MiB | **Slot A（Active）**：`flash_dfu` 链接的原始 `usb_i2c` 应用，入口 `0x8004_0004`，首字为 `0x48504D21` (`HPM!`) | Bootloader 仅从已验签的 Slot B/C 复制写入 |
| `0x0014_0000 .. 0x0023_FFFF` | 1 MiB | **Slot B（Staging）**：`256 B ubt_fw_header_t + 应用载荷` | `CMD_BOOT_BEGIN/CHUNK/FINISH` |
| `0x0024_0000 .. 0x0033_FFFF` | 1 MiB | **Slot C（Backup）**：上一版已 `Confirm` 固件的完整签名备份 | 在下一次升级 `BEGIN` 擦除 Slot B 前自动备份 |
| `0x0034_0000 .. 0x0034_1FFF` | 2 × 4 KiB | **Ping-Pong Boot Meta v2**：128 B `ubt_boot_meta_t` 双扇区交替写入 | 单调 `seq` + `device_binding_tag` + IEEE CRC32 |

## 2. 签名镜像格式（`.ubtfw` v1）

- 文件由 `256 B ubt_fw_header_t` + `payload_size` 字节（经 `flash_dfu` + `_dfu_bl_length=0x40000` 链接的 `usb_i2c_<mcu>_slot.bin`）构成。
- 头部前 72 字节依次为：
  `magic(u32='UBF1') | header_version(u16=1) | header_size(u16=256) | target_id(u32=1 HPM6360 / 2 HPM6260) | flags(u32) | load_addr(u32=0x80040000) | payload_size(u32) | fw_major/minor/patch(3×u32) | build_seq(u32) | payload_sha256[32]`
- `0x48..0x87`（64 B）：对前 72 字节的 **Ed25519**（RFC 8032，`S < L` 防延展检查）签名；`0xFC..0xFF`（4 B）：前 252 字节 IEEE CRC32。
- 载荷首 4 字节必须为 `0x48504D21`（HPM SDK `BOARD_DFU_SIGNATURE`）。

## 3. USB 命令集（`0x60..=0x66`）

沿用主协议 8 B 请求/回复头（little-endian，64 B + 1 字节填充与全速/高速 MPS 填充规则相同）。Bootloader（`usb_i2c_boot 0.1 (<MCU>)`）与 Slot A App（`usb_i2c 0.7 (<MCU>)`）共用 VID:PID `1209:0001`、产品字符串 `"usb_i2c"` 及 MS OS 1.0/2.0 WinUSB 自动绑定描述符，主机端通过 `PING` 字符串与 `0x60 BOOT_INFO` 的 `mode` 字段区分。

| 命令 | 方向与长度 | 适用模式 | 语义 |
| --- | --- | --- | --- |
| `0x60 BOOT_INFO` | w0 / r64 | 全部模式 | 返回 `mode` (`0=standalone, 1=bootloader, 2=slot_app`)、`state` (`0..4`)、`boot_attempts`/`max_attempts`、`last_error`（含 `25=binding_mismatch`、`26=crypto_hw`）、`slot_c_valid`、active/staging/slot_c/running 版本、16 B 只读 UID 与 `0x34..0x3F` 一机一密 EXIP 遥测字段（`flash_enc_mode`、`flash_enc_flags`、`otp_security_flags`、8 B `key_fp`） |
| `0x61 BOOT_BEGIN` | w256 / r0 | Bootloader | 先验签 `ubt_fw_header_t`；若当前已 `Confirmed` 且 Slot B 为当前镜像，先备份到 Slot C，再擦除 Slot B 并写入头部 |
| `0x62 BOOT_CHUNK` | w(4+N) / r0 | Bootloader | `u32 offset` 顺序续传（单包载荷 `1..=4096 B`）写入 Slot B |
| `0x63 BOOT_FINISH` | w0 / r32 | Bootloader | 全片回读 Slot B 复算 SHA-256、Ed25519 签名与 `HPM!` 幻数；返回 32 B SHA-256 |
| `0x64 BOOT_COMMIT` | w0 / r0 | Bootloader | 写 Meta `COPY_B_TO_A` → 搬运并校验 Slot A → 写 Meta `TRIAL(boot_attempts=0, max=3)` |
| `0x65 BOOT_CONFIRM` | w0 / r0 | Bootloader / Slot A App | 将 `TRIAL` 转为 `CONFIRMED`（清空 `boot_attempts` 与 `last_error`） |
| `0x66 BOOT_REBOOT` | w1 / r0 | 全部模式 | `payload[0]=1` 写 `HPM_BGPR[0]` 停留标志并在 USB IN 完成后软件复位进入 Bootloader；`=0` 清标志并正常重启 |

## 4. 掉电恢复与 3 次未确认自动回滚

1. **搬运断电恢复**：若重启时 Ping-Pong Meta 处于 `COPY_B_TO_A`，Bootloader 优先复验 Slot B 并继续完成 `B -> A` 搬运；仅当 Slot B 不可恢复时回退 Slot C。
2. **试运行计数**：每次从 `TRIAL` 跳转 Slot A 前，Bootloader 将 `boot_attempts` 加 1 并写入相反 Meta 扇区：第 1/2/3 次正常跳转到新固件。
3. **自动回滚**：若第 4 次复位仍未收到 `CMD_BOOT_CONFIRM`（`boot_attempts >= 3`），或 Slot A 校验被破坏，Bootloader 写 `ROLLBACK_C_TO_A`（即使回滚中途断电也会在下次上电续完），将 Slot C 恢复到 Slot A，置 `state = CONFIRMED` 与 `last_error = ROLLBACK_MAX_ATTEMPTS (1)` 并直接启动旧版本。

## 5. 构建与 CLI 示例

```sh
# 1. 构建 HPM6360 Bootloader（0x80000000）与 Slot A App（0x80040000）；若为 HPM6260 改为 hpm6260
tools/build_firmware.sh hpm6360 bootloader
tools/build_firmware.sh hpm6360 slot

# 2. 打包并签名 .ubtfw（--dev-key 仅限台架原型；HPM6260 请加 --target hpm6260）
usb-i2c boot pack --target hpm6360 \
  --input firmware/usb_i2c/build-hpm6360-slot/output/usb_i2c_hpm6360_slot.bin \
  --output app_hpm6360.ubtfw --version 0.7.0 --seq 1 --dev-key
usb-i2c boot verify app_hpm6360.ubtfw

# 3. 经 USB 上传并确认 / 查看状态
usb-i2c boot info
usb-i2c boot flash app_hpm6360.ubtfw --confirm
usb-i2c boot reboot --to bootloader
```

## 6. 一机一密 Flash 加密与防移植

升级包 `.ubtfw` 继续保持通用签名分发；Bootloader 在验签后基于片内只读 `UID/UUID` 与 `KEYM/SDP` 硬件混淆派生设备唯一密钥，将 Slot B / Slot C（AES-128-CTR）与 Slot A（XPI0 硬件 EXIP 实时解密执行）全部以密文形式落盘，并在 Meta v2（128 B）中写入设备绑定标签。移植 Flash 到其他芯片会在启动校验阶段直接拒绝并停留 Bootloader。详情与量产 OTP 锁死 SOP 见 [flash-encryption-and-otp.md](flash-encryption-and-otp.md)。
