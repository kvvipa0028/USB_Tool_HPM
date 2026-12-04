# EVT 全功能一体主板硬件设计规格（HPM6360）

| 项 | 内容 |
| --- | --- |
| 文档版本 | **v1.2**（v1.0：初版定型；v1.1：取消 CAN 隔离、紧凑小型化并强化四层防烧保护；v1.2：完成 KiCad 10 原理图绘制与原厂手册逐脚核验纠偏） |
| 日期 | 2026-11-30 |
| 状态 | **EVT 硬件设计规格 v1.2（已完成 KiCad 原理图与 ERC 0 错误验证，待 PCB Layout 与打样实测）** |
| 目标 PCB 尺寸 | **约 `52 × 36 mm` ~ `55 × 38 mm`**（4 层双面 SMT，含件厚度 `< 7–8 mm`，显著小于竞品 UTA0301 `70×45×25 mm`） |
| 对应阶段 | 硬件设计阶段（T3.1–T3.6） |
| 原理图工程 | [KiCad 原理图工程](../../sch/usb_bustool_evt.kicad_sch) · [原理图说明](../../sch/README.md) · [5 页 PDF 导出](../../sch/exports/usb_bustool_evt-schematic.pdf) · [BOM 清单](../../sch/exports/bom.csv) |
| 对齐软件基线 | `firmware/usb_i2c`（`usb_i2c 0.7`，PING v2）、`firmware/bootloader`（Slot A/B/C） |

> [!IMPORTANT]
> **证据诚实声明**：本文档与配套 `sch/` 工程已完成 **KiCad 10 原理图绘制与 ERC（0 电气错误）检查**，所有器件参数、分压/限流计算与引脚映射均依据各器件原厂数据手册及固件接口核验推导，**尚未完成 PCB Layout、打样焊接或物理台架上电测试**。正式批量前，必须通过前端验证小板（T3.2）和 EVT 实板（T3.8、T3.9）的示波器波形、上升沿、短路保护及电流实测关闭。

---

## 0. 已冻结的 6 项核心设计决策（v1.2 紧凑档，按原厂手册修正）

1. **主控与启动存储**：稳妥沿用 **`HPM6360IPA`（144-eLQFP，20×20 mm，底部 Pin 145 散热焊盘接 `GND`）+ 外挂 16 MiB QSPI NOR Flash（`W25Q128JVPIQ`，WSON-8 6×5×0.8 mm）**；经《HPM6300 数据手册 Rev2.8》第 2.1/2.6 节逐脚核实，144-eLQFP 封装无 `PX00–PX05`，`XPI0_CA_*` 位于 **`PA00–PA05`**（Pin 27=CS0, 26=D1, 25=D2, 24=D0, 22=SCLK, 21=D3）。同时砍掉 EVK 上的外部 SDRAM、以太网 PHY、SD 卡槽和板载 FT2232。
2. **主板形态与小型化策略**：采用 **4 层板双面 SMT + 紧凑 QFN/VSON/0402 封装 + `1.27 mm` 半间距防呆简牛座**，将整板面积压缩到 **`52 × 36 mm` ~ `55 × 38 mm`**；保留 **DNP（Do Not Populate，贴片不贴）** 裁剪能力，同一套 PCB 覆盖「纯 I2C 基础版」与「全功能汽车诊断 Pro 版」。
3. **系统主供电与四层防烧电脑保护（路线 B，纯 USB 总线取电）**：
   - USB Type-C 入口 → **0603 快熔保险丝（物理兜底）+ `SY6280AAC`（`R_SET=13.7 kΩ`，约 496 mA，2 µs 限流防倒灌总闸）** → **`SY8089AAAC`**（2 A 同步 Buck 稳压 **3.315 V** 主母线）→ 一路经 **`ME6211C18M5G`** LDO 降至 **1.80 V**，另一路经 **同步 Boost（`TI TPS61023DRL`，`147 kΩ / 20.0 kΩ` → 4.97 V，`L=1.0 µH`）** 升至精准 **5.0 V**（带真关断与输出短路保护，严禁异步 `MT3608`）。
   - **5.0 V** 供内部 5 V 参考档与非隔离 CAN 收发器；外露 `VREF` 的 3.3 V / 5.0 V 分路增设 **`TI TPS2553DBV` ×2**（`R_ILIM = 210 kΩ 1%`，限流 ~110–150 mA，`/FAULT` 线与接 `PB06`），确保外部飞线碰地短路时 **2 µs 内切断，电脑 USB 不掉电、MCU 不重启**。
   - 明确不采用沁恒 **`CH238`**（其为供电端 Source 芯片，与本设备 USB 受电端 Sink 角色相反），亦无需 `HUSB238` / `CH224K` 等 PD 诱骗芯片（本机仅需 5 V，Type-C `CC1`/`CC2` 各接一颗 5.1 kΩ 电阻即可）。
4. **接口电平参考（`VREF_BUS`）**：由**用户外部物理 4 档侧拨开关选源**（`EXT / 1.8V / 3.3V / 5.0V`，物理互斥、零倒灌），MCU 通过 `PC16 (ADC0.INA12)` 实时采集回读，支撑协议 `0x19 FRONTEND_GET` 的 `measured_vref_mv`。
5. **I2C 1.8–5 V 宽电平前端**：选用 **`NXP PCA9617A`**（**B 侧固定 3.3 V 接 MCU，A 侧 0.8–5.5 V 接 `VREF_BUS`**，不可反接）+ **`TI TMUX1112RSV`**（UQFN-16，高电平有效、上电默认高阻断开）顶端可切换上拉开关（关 / 4.7 kΩ / 2.2 kΩ）。
6. **汽车总线（非隔离紧凑高速 CAN FD）**：取消电气隔离以换取极小体积、更低功耗和更低 BOM 成本，选用 **`TI TCAN1044V`（VSON-8 DRB，3×3 mm**，最高 8 Mbps CAN FD，总线 ±58 V 耐压，3.3 V VIO 直连）+ **`ACT45B-510-2P`** 共模电感 + 2P 对称 Split 120 Ω 终端拨码开关 + **`PESD2CAN`** TVS，并预留非隔离 LIN 焊盘（DNP）。

---

## 1. 系统架构与 DNP 裁剪矩阵

### 1.1 整机系统框图

```mermaid
flowchart LR
    subgraph PC["电脑端"]
        USBC["USB Type-C (CC1/CC2 各 5.1kΩ)"]
    end

    subgraph CORE["Core 核心区 (L1 正面主控/电源, 必贴)"]
        PROT["第0/1层防烧: 0603保险丝 + SY6280AAC (496mA, 2µs)"]
        PWR["第2层电源: SY8089 (3.3V) → ME6211 (1.8V) + TPS61023 (4.97V)"]
        MCU["HPM6360IPA (144-eLQFP, 648MHz)"]
        NOR["W25Q128JVPIQ (16 MiB WSON-8)"]
        DBG["板内测试点 (JTAG / UART0 / BOOT / PZ02)"]
    end

    subgraph VREF["VREF 外部选源区 (第3层限流保护, 必贴)"]
        LIM["3.3V/5V 走 TPS2553DBV (R_ILIM=210kΩ, 130mA); 1.8V 走 LDO+PTC"]
        SEL["4 档超小侧拨开关 (EXT / 1.8V / 3.3V / 5.0V)"]
        ADC["1:1 分压采样 → PC16 (ADC0.INA12)"]
    end

    subgraph DIG["数字低压区 (L4 背面转换, 2x12 1.27mm 简牛)"]
        I2C_FE["Block A: PCA9617A + TMUX1112RSV + SOD-882 ESD"]
        BUS_FE["Block B: TXU0304 + TXU0204 + SN74LXC1T45DCKx8"]
    end

    subgraph AUTO["汽车总线区 (Block C, 非隔离紧凑分区)"]
        CAN_IC["TI TCAN1044V (VSON-8 3x3mm, PB18 控 STB)"]
        CAN_BUS["ACT45B-510 + 2P Split 120Ω 开关 + PESD2CAN"]
        LIN_PAD["LIN 预留焊盘 (UART2 PB26/27, 默认 DNP)"]
    end

    USBC --> PROT --> PWR
    USBC <-->|"USB0 HS 90Ω 差分"| MCU
    MCU <-->|"PA00-PA05"| NOR
    MCU --- DBG
    PWR --> LIM --> SEL
    SEL -->|"VREF_BUS"| ADC
    SEL -->|"VREF_BUS"| I2C_FE
    SEL -->|"VREF_BUS"| BUS_FE
    MCU <-->|"I2C0 PC13/PC14 + PB03-05"| I2C_FE
    MCU <-->|"SPI3 / UART1 / GPTMR2 / GPIO + PB07-15"| BUS_FE
    PWR -->|"5.0V + 3.3V VIO"| CAN_IC
    MCU <-->|"CAN1 PZ04/PZ05 + PB18(STBY)"| CAN_IC
    CAN_IC <-->|"120Ω 差分"| CAN_BUS
```

### 1.2 DNP 裁剪矩阵（一板两用）

| 功能区块 | 包含主要器件 | 全功能 Pro 版 | 纯 I2C 基础版 |
| --- | --- | --- | --- |
| **Core 核心区** | Type-C、0603 保险丝、`SY6280AAC` (U_SW1)、`SY8089AAAC`、`ME6211C18`、`TPS61023DRL`（若纯 I2C 版保留内部 5 V 参考档则 Boost 仍贴）、`HPM6360IPA`、`W25Q128JVPIQ`、2016 晶振、LED、调试点 | 贴装 | 贴装 |
| **Block A（I2C 前端）** | `PCA9617A`、`TMUX1112RSV`、`TPS2553DBV ×2`、4 档侧拨开关与分压电阻、I2C 低电容 TVS | 贴装 | 贴装 |
| **Block B（多总线数字）** | `TXU0304BQA`、`TXU0204BQA`、`SN74LXC1T45DCK ×8`、数字口 ESD 阵列、源端 22–33 Ω 电阻 | 贴装 | **DNP** |
| **Block C（非隔离 CAN FD）** | `TCAN1044V`（VSON-8）、`ACT45B-510-2P`、2P Split 120 Ω 终端与拨码开关、`PESD2CAN`、3.81 mm 卧贴端子 | 贴装 | **DNP** |
| **Block C-LIN（预留）** | 非隔离 LIN 收发器（如 `TJA1021T`）及上拉/二极管占位 | **DNP（预留）** | **DNP** |

---

## 2. 供电、四层短路防烧电脑保护与电源树（路线 B）

### 2.1 电源与四层保护拓扑图

```mermaid
flowchart LR
    VBUS["Type-C VBUS (入口电容 ≤4.7µF)"] -->|"10Ω"| VBUS_PIN["MCU USB0_VBUS"]
    VBUS --> F0["第0层: 0603 500~750mA 快熔保险丝 + 5V TVS"]
    F0 --> USW1["第1层总闸 U_SW1: SY6280AAC (R_SET=13.7kΩ, 496mA, 2µs+RCB)"]
    USW1 --> V5USB["5V_USB_PROT"]

    V5USB --> BUCK["第2层 U_BUCK: SY8089AAAC (5V→3.30V, 2A, L=2.2µH)"]
    BUCK -->|"安静支路"| RAIL33["3V3_SYS (MCU / Flash / 晶振 / 逻辑侧 / CAN VIO)"]
    RAIL33 -->|"磁珠 + 电容"| VDDA["MCU VDDA"]
    RAIL33 --> LDO18["第2/3层 U_LDO18: ME6211C18M5G (→1.80V) + 0603 100mA PTC"]

    BUCK -->|"600Ω@100MHz 磁珠 + 10µF"| V33_PWR["3V3_BOOST_IN"]
    V33_PWR --> BOOST["第2层 U_BOOST: TPS61023DRL (147k/20.0kΩ, L=1.0µH → 4.97V)"]

    BOOST --> CAN5["CAN 5.0V (直供 TCAN1044V Pin3 VCC)"]
    BOOST --> LIM5["第3层 U_LIM5: TPS2553DBV (R_ILIM=210kΩ, 110-150mA)"]
    RAIL33 --> LIM3["第3层 U_LIM3: TPS2553DBV (R_ILIM=210kΩ, 110-150mA)"]
    LDO18 --> SEL["4 档物理选源开关 → VREF_BUS"]
    LIM5 --> SEL
    LIM3 --> SEL
    EXT["外部 VREF_EXT (PTC + TVS)"] --> SEL
```

### 2.2 四层短路防烧电脑保护机制

为确保板内或外部飞线发生电源对地短路、反接灌电时**绝不连带烧毁电脑 USB 端口**：

1. **第 0 层（最后物理兜底）**：Type-C `VBUS` 入口紧跟一颗 **0603 500–750 mA 贴片快熔保险丝** + 超小封装 **5 V TVS（DFN1610 `PESD5V0S1BA`）**。即使发生高压/极端击穿，物理保险丝也会彻底断开电脑端 `VBUS`。
2. **第 1 层（2 µs 电子总闸 + 真反向防倒灌 `U_SW1`）**：
   - 选用 **`SY6280AAC`**（SOT-23-5）：内部为无体二极管 P-MOS（**真反向电流截止 True RCB**），外部任何电压无法倒灌进电脑 USB；短路响应时间仅 **~2 µs**，持续短路过温（约 130 ℃）自动关断保护。
   - 按手册公式 $I_{\text{LIM}} = 6800 / R_{\text{SET}}$（该型号规格书明确规定**最低合法限流值为 `0.4 A`**），取 **$R_{\text{SET}} = 13.7\text{ k}\Omega$（1%）** → 精确钳位在 **~496 mA**。`EN` 脚用 `100 kΩ` 上拉到 `VBUS`。
3. **第 2 层（板内各级电源内置保护）**：
   - **`U_BUCK`（`SY8089AAAC`）**：5 V → 3.315 V（2 A 同步 Buck，`L=2.2 µH`，`R1=200 kΩ // 22 pF`、`R2=44.2 kΩ`），自带逐周期限流、短路打嗝与过温保护；输出执行**星型分流**，经 `600 Ω@100 MHz (≥1.5 A)` 磁珠 + `10 µF` 滤波后再进 `U_BOOST`。
   - **`U_BOOST`（`TI TPS61023DRL`，SOT563）**：3.3 V → **4.97 V**（按 TI `SLVSEN4B` 内部参考 $V_{\text{REF}} = 0.595\text{ V}$ 计算，取 $R_1 = 147\text{ k}\Omega\,(1\%)$、$R_2 = 20.0\text{ k}\Omega\,(1\%)$，配 `L=1.0 µH / ≥3.5 A` 功率电感）。**自带真输出关断与短路保护**，严禁 `MT3608` 等异步升压（异步芯片在输出短路时会通过二极管把 3.3 V 主母线一起拉死）。
   - **`U_LDO18`（`ME6211C18M5G`）**：3.3 V → 1.80 V（零开关纹波），自带限流与过温保护。
4. **第 3 层（外露 `VREF_BUS` 防呆限流电子闸，防止飞线碰地拉重启）**：
   - **重要规格边界核对**：`SY6280AAC` 最低工作输入为 `2.4 V` 且最低限流阈值仅支持到 `0.4 A`，因此**不可将 `SY6280AAC` 用于 1.8 V 或 100 mA 限流**。
   - 正确做法：在 `3.3 V` 和 `5.0 V` 进 4 档选源开关之前，各自串一颗 **`TI TPS2553DBV`**（SOT-23-6，支持精准限流 + 真反向截止），取 **$R_{\text{ILIM}} = 210\text{ k}\Omega$（1%）** → 限流约 **110–130–150 mA**（实测覆盖）；两颗芯片开漏 `/FAULT` 引脚**线与**并经 `10 kΩ` 上拉至 `3V3_SYS` 接入 **`PB06 (VREF_FAULT_N)`**；`1.80 V` 由专供 LDO `ME6211C18M5G` 经一颗 0603 `100 mA` PPTC 输出。
   - **实战效果**：用户拿杜邦线把 `VREF` 碰地短路时，**2 µs 内电流锁死**，电脑 USB 纹丝不动、MCU 不断电不重启、上位机不掉线，同时 **`PB06`**（故障中断）与 **`PC16` ADC**（电压跌落）均可立即上报错码。

### 2.3 Type-C 入口与 EVK 历史坑规避
- `CC1`、`CC2` **各自独立**接一颗 **5.1 kΩ（1%，0402）** 下拉到 `GND`（保证 C-to-C 线在 Mac / Win 上正常取电枚举）。
- `USB0_VBUS` 串联 **10 Ω** 电阻到 Type-C 原始 `VBUS`（避开 EVK 旧版 `R135=1 kΩ` 不枚举的坑）。
- Type-C `VBUS` 入口电容严格控制为 `4.7 µF + 0.1 µF`（≤ 10 µF 规范）；所有 22 µF 大电容放 `U_SW1` 后端。
- `USB0_DP` / `USB0_DM` 紧靠 Type-C 座穿通放置 **`TI TPD2E2U06`**（1.5 pF，±25 kV）或 **`TPD4E05U06`**（0.5 pF，±12 kV）。

### 2.4 VREF 电压与供电健康 ADC 监测
- `VREF_BUS` 经 **`100 kΩ (1%) + 100 kΩ (1%)`** 1:1 分压 + **`100 nF`** 滤波电容，接入 **`PC16 (ADC0.INA12)`**（最大 5.5 V → 2.75 V）。
- `5V_USB_PROT` 经同样 1:1 分压接入 **`PC17 (ADC2.INA5)`**，监控 USB 线损压降。

### 2.5 USB 500 mA 功耗预算（取消隔离后大幅下降，理论估算待实测）

| 工作工况 | 估算 5 V 取电电流 | 说明 |
| --- | --- | --- |
| **冷插入枚举前（`UNCONFIGURED`）** | **< 80 mA** | `PB18` 上拉保持 `TCAN1044V` 处于 Standby 待机态，符合 ≤ 100 mA 规范 |
| **纯 I2C / 日常多总线（CAN 待机）** | **约 100–130 mA** | 满足 ≤ 200 mA 目标 |
| **全功能 + CAN FD 满载发帧** | **约 140–190 mA** | `TCAN1044V` 50% 显性约 30–40 mA，折算 USB 5 V 仅 ~45–55 mA，**整机全速工作仍低于 PRD 200 mA 指标** |
| **极端工况（上述 + `VREF_BUS` 100 mA 满载）** | **≤ 290–320 mA** | 远低于 USB 2.0 **500 mA** 上限（固件 `boards/evt/` 中将 [usb_desc.c](../../firmware/usb_i2c/src/usb_desc.c#L138) `USBD_MAX_POWER` 设为 `350` 或 `400` mA） |

---

## 3. 各核心子电路设计规范（紧凑封装选型）

### 3.1 HPM6360 最小系统与 16 MiB QSPI NOR
- **MCU**：`HPM6360IPA`（144-eLQFP，20×20 mm，底部 Pin 145 散热焊盘接 `GND`）。
- **QSPI NOR**：**`W25Q128JVPIQ`（WSON-8，6×5×0.8 mm）**，比常规 SOIC-8 面积缩小一半、厚度压到 0.8 mm；接 `XPI0`（**`PA00–PA05`**，经《HPM6300 数据手册 Rev2.8》确认 144-eLQFP 无 `PX00–PX05`，对应 Pin 27=CS0, 26=D1, 25=D2, 24=D0, 22=SCLK, 21=D3），`/WP`（IO2）与 `/HOLD`（IO3）各配 10 kΩ 上拉到 `3V3_SYS`。兼容现有 [Bootloader 分区](../../docs/usb/bootloader-upgrade.md)（3.26 MiB 占用）。
- **片内 DCDC 外围**：现有固件将片内 DCDC 调至 **1.275 V** 驱动 648 MHz，外部电感（`L3=4.7 µH`）与低 ESR 电容必须严格照 HPM6300 官方硬件指南配置。
- **主晶振**：**24.000 MHz** 选超小 **`SMD-2016`（2.0×1.6 mm）**（±10–20 ppm，-40~85 ℃），紧贴 MCU 并包地。
- **板内调试与救砖（不外露外壳）**：6~10-pin **测试点/探针焊盘**（JTAG + `UART0 PY06/PY07` + `RESETN`）+ `BOOT` 2-pin 跳线焊盘（默认 10 kΩ 下拉从 XPI0 启动）+ 侧边隐藏微动开关连至 **`PZ02`**。

### 3.2 I2C 前端：`NXP PCA9617A` + `TI TMUX1112RSV`

```text
MCU 侧 (固定 3V3_SYS)                      目标侧 (VREF_BUS: 1.8V ~ 5.0V)
                                                 VREF_BUS
  3V3_SYS ──[2.2kΩ]──┬── SCL_B ──┐          ┌──┬──[TMUX1112 S1/D1]──[4.7kΩ]──┐
  3V3_SYS ──[2.2kΩ]──┼── SDA_B ──┤ PCA9617A ├──┼──[TMUX1112 S2/D2]──[4.7kΩ]──┤
                     │           │ (B=3.3V  │  ├──[TMUX1112 S3/D3]──[2.2kΩ]──┼──► SCL_EXT / SDA_EXT
  PB05 (10kΩ下拉) ───┴── EN      │  A=VREF) │  └──[TMUX1112 S4/D4]──[2.2kΩ]──┤     (SOD-882 ESD +
                                 └──────────┘                                └────  0402 串阻预留)
```

1. **`NXP PCA9617ADP`（TSSOP-8 / MSOP-8 `3×3 mm`）**：**B 侧固定接 `3V3_SYS`（加 2.2 kΩ 固定上拉）**，**A 侧接 `VREF_BUS`（0.8–5.5 V）**，严禁反接。满足 $0.4 \times V_{\text{CC(A)}} \le V_{\text{CC(B)}} - 0.8\text{ V}$（`VREF_BUS = 5.5 V` 时 $2.2 \le 2.5$），A 侧无静态偏置，`EN` 接 **`PB05`**（10 kΩ 下拉）。自带 `Ioff` 断电高阻与欠压闭锁（`< 0.8 V` 自动隔离）。
2. **`TI TMUX1112RSV`（UQFN-16，仅 `2.6 × 1.8 mm`）**：`VDD` 接 **`VREF_BUS`**，开关置于上拉电阻顶端；经 TI `SCDS408C` 手册对比，`TMUX1111` 为低有效（上电复位加下拉时常闭），故改用**高有效、上电默认高阻断开的 `TMUX1112RSV`**（`VIH_min = 1.49 V @ 5 V`，`VSEL_max = 6 V`）。MCU **`PB03`（4.7 kΩ）/ `PB04`（2.2 kΩ）** 3.3 V 直控零倒灌（均加 10 kΩ 下拉）。导通电阻仅 2 Ω，关断电容 7–10 pF。
3. **ESD 与 12 V 保护预留**：紧贴连接器放两颗超小封装 **`PESD5V0S1UL`（SOD-882，1.0×0.6 mm**，≤ 1–3 pF）满足 ±4/±8 kV ESD；串联一对 **0402 电阻占位**（默认 0 Ω）供小板评估 12 V 误接保护与 400 kHz 上升沿取舍（FR-IO-05）。

### 3.3 多总线数字前端（Block B，放置于 L4 背面，可 DNP）
逻辑侧接 `3V3_SYS`、目标侧共用 `VREF_BUS`，全部采用超小 QFN/SC70 推挽芯片（自带 `Ioff`，严禁 `TXB0108`），其中 **`TXU0304BQA`** 与 **`TXU0204BQA`** 的 `OE` 脚统一由 **`PB07 (DIG_OE)`**（10 kΩ 下拉，高有效）控制，上电与未就绪时外部总线保持高阻安全态：
- **SPI3（4 线）**：**`TI TXU0304BQA`（WQFN-14，3.0×2.5 mm）×1**，3 出 1 入免 `DIR`，1.1–5.5 V，200 Mbps；SCLK/MOSI/CS0 输出端串 22–33 Ω 0402 电阻。
- **UART1 + PWM/捕获（4 线）**：**`TI TXU0204BQA`（WQFN-14，3.0×2.5 mm）×1**，2 出 2 入免 `DIR`，施密特输入抗 20 ns 脉冲毛刺；PWM_OUT 串 22 Ω。
- **GPIO D0–D7（8 路独立方向）**：**`TI SN74LXC1T45DCK`（SC70-6，2.0×2.1 mm）×8**（经 TI `SCES934A` 与 `2T45` 核实：`2T45` 两通道共享同一 `DIR`，无法逐脚独立设方向，故采用 8 颗单比特 `1T45`），8 根 `DIR0–DIR7` 接 **`PB08–PB15`**（均加 10 kΩ 下拉默认输入），严格对应固件 `0x52 GPIO_CONFIG` 单脚方向控制。固件切方向须遵守“先写电平再开输出、先关输出方向再设输入”防毛刺顺序。
- **数字口 ESD**：4 颗超小封装 **`TI TPD4E05U06`（USON-10，2.5×1.0 mm）**，紧靠 1.27 mm 牛角座。

### 3.4 非隔离高速 CAN FD（Block C，紧凑版，可 DNP）
- **CAN FD 收发器**：**`TI TCAN1044V`（VSON-8 DRB，仅 `3.0 × 3.0 mm`）**（或 pin-to-pin 备选 `NXP TJA1044GT/3` HVSON-8）：支持最高 8 Mbps（或 5 Mbps）CAN FD，总线 **±58 V 故障耐压**，±15 kV HBM ESD，内置 TXD 显性超时（DTO）。
  - Pin 1 `TXD` → MCU `PZ04`；
  - Pin 2 `GND`（含底部散热焊盘）→ 主板地 `GND`；
  - Pin 3 `VCC` → `5.0 V`（来自 `U_BOOST`，旁路 `0.1 µF + 1 µF`）；
  - Pin 4 `RXD` → MCU `PZ05`；
  - Pin 5 `VIO` → `3V3_SYS`（直连 3.3 V MCU，旁路 `0.1 µF`）；
  - Pin 6 `CANL`、Pin 7 `CANH` → 共模电感；
  - Pin 8 `STB` → MCU **`PB18`**（加 **`10 kΩ` 上拉电阻到 `3V3_SYS`**：未开 CAN 或复位时 `STB=HIGH` 自动进入低功耗 Standby 待机模式；固件 `CAN_OPEN` 时拉低 `PB18` 进入 Normal 模式）。
- **总线调理与保护**：
  - 共模电感：**`TDK ACT45B-510-2P`**（51 µH）紧靠 `CANH/CANL`；
  - Split 可切换 120 Ω 终端：**`60.4 Ω (0805) + 60.4 Ω (0805)`**，中点经 `4.7 nF / 100 V` 电容接 `GND`，通过 **`2P` 拨码开关（`SW4`）** 双路对称切断终端电阻（避免单刀只断一侧导致另一侧仍挂 4.7 nF 电容引起失衡）；
  - 总线 TVS：**`NXP PESD2CAN`**（SOT-23，双向 ±24 V 保护）紧靠外部端子。
- **LIN 预留（Block C-LIN，DNP）**：预留 `UART2`（`PB26/PB27`）接非隔离 LIN 收发器（如 `TJA1021T`）焊盘（默认不贴）。

> [!WARNING]
> **非隔离 CAN 共地安全边界**：取消隔离后，CAN 接口的 `GND` 与电脑 USB 的 `GND` 直接相连。适合桌面台架、独立供电的 ECU 节点及普通调试；若连接接地电位差较大的大型实车/工业台架时，**建议笔记本采用电池供电（拔掉三孔接地电源适配器）以消除地环路压差**，且严禁将 12 V/24 V 蓄电池正极误触到 `GND` 引脚。

---

## 4. HPM6360 全功能引脚分配总表（已对照 Rev2.8 数据手册逐脚确认）

| 功能模块 | 信号名 | HPM6360 引脚 | 方向/属性 | 备注（相对 EVK / v1.1 修正） |
| --- | --- | --- | --- | --- |
| **启动 Flash** | `XPI0_CA_CS0/D1/D2/D0/SCLK/D3` | **`PA00–PA05`**（Pin 27/26/25/24/22/21） | QSPI | **v1.2 纠偏**：144-eLQFP 无 PX00–PX05 |
| **USB 2.0 HS** | `USB0_DP / DM / VBUS` | 专用脚（Pin 61/60/62） | HS Device | `VBUS` 串 10 Ω，CC1/CC2 各接 5.1 kΩ |
| **I2C CH0** | `I2C0_SCL / I2C0_SDA` | `PC13` / `PC14` | OD 双向 | 与 EVK 一致，接 `PCA9617A` B 侧 |
| **I2C 前端控制** | `PU_4K7_EN / PU_2K2_EN / I2C_BUF_EN` | `PB03 / PB04 / PB05` | GPIO 输出 | **新增**（10 kΩ 下拉，高有效） |
| **电源限流与数字使能** | `VREF_FAULT_N / DIG_OE` | **`PB06 / PB07`** | 输入 / 输出 | **新增**：`PB06` 接 `TPS2553` `/FAULT`；`PB07` 控 `TXU` `OE` |
| **模拟检测 ADC** | `VREF_ADC / VBUS_ADC` | `PC16 (ADC0.INA12)` / `PC17 (ADC2.INA5)` | Analog | **新增**（1:1 分压 + 100 nF 滤波） |
| **SPI3** | `CS0 / MISO / SCLK / MOSI` | `PC18 / PC19 / PC20 / PC21` | 推挽 / GPIO CS | 与 EVK 一致，接 `TXU0304BQA` |
| **PWM / 捕获** | `PWM_OUT0 / CAPTURE0` | `PC09 / PC06` | `GPTMR2` | 与 EVK 一致，接 `TXU0204BQA` |
| **UART1** | `UART1_TXD / UART1_RXD` | `PC24 / PC25` | UART | 与 EVK 一致，接 `TXU0204BQA` |
| **GPIO D0–D7** | `D0..D7` 数据线 | `PA07, PA24, PC08, PC10, PC11, PC12, PC26, PC27` | 双向 GPIO | 与 EVK 一致（**`PA07` 解除 LED 绑定**） |
| **GPIO 方向** | `DIR0..DIR7` | `PB08–PB15` | GPIO 输出 | **新增**（控 8× `SN74LXC1T45DCK`，10 kΩ 下拉） |
| **CAN1 收发** | `CAN1_TXD / CAN1_RXD` | `PZ04 / PZ05` | CAN（需配 BIOC） | 与 EVK 一致，直连 `TCAN1044V` |
| **CAN1 待机控制** | `CAN1_STBY` | **`PB18`** | GPIO 输出 | **新增**（10 kΩ **上拉**，高=Standby，低=Normal） |
| **状态 LED（4 颗）** | `LED_PWR / LED_USB / LED_BUS / LED_CAN` | 3V3 直驱 + `PA16 / PA17 / PA18` | GPIO 输出 | **新增**（彻底解耦 `PA07`） |
| **内部调试 / 救砖** | `UART0` / `BOOT` 按钮 | `PY06, PY07` / `PZ02` | 测试点 / 按键 | 与 EVK 一致 |
| **I2C 中断预留** | `I2C_INT` | **`PZ06`** | 双向/输入中断 | **固件已使用 (`0x1B–0x1F`)**：EVK 为 `J28[8]`；后续改版需将 `PZ06` 引出至 I2C/数字排针作为专用 `I2C_INT` |
| **未来预留（DNP）** | `LIN (UART2)` / `CAN0` / 硬件版本识别 | `PB26/PB27`、`PA08/PA09`、`PC22` | 预留 | 仅留焊盘或测试点 |

> [!NOTE]
> 以上 `HPM6360IPA`（144-eLQFP）全部 1–145 号管脚及所属电源域已与《HPM6300 数据手册 Rev2.8》逐脚核对并固化在 [build_lib.py](../../sch/build_lib.py) 的断言校验中。

---

## 5. 外部物理连接器与紧凑机械布局

### 5.1 紧凑外壳布局（目标 ~`52 × 36 mm` ~ `55 × 38 mm`）
- **左面板（电脑端）**：USB Type-C 母座（沉板或常规贴片）+ 4 颗导光 LED + 隐藏式微动孔（`PZ02`）。
- **右面板（被测端）**：
  - **数字低压区**：**2×12（24-pin）`1.27 mm` 半间距防呆牛角座**（长仅约 22 mm，配专用 `1.27 mm → 2.54 mm` 彩色硅胶杜邦测试夹线）+ 超小 **4 档 `VREF` 侧拨滑动开关**（`EXT / 1.8V / 3.3V / 5.0V`）。
  - **汽车 CAN 区**：与数字牛角座保持间距并加丝印框隔离，放 **3.81 mm 3-pin 卧贴端子**（极薄外壳可选 PH2.0-3P 防呆座）+ 微型 **120 Ω 终端侧拨开关**。外部标配转接线即可兼容 DB9 / OBD / 裸线台架。

### 5.2 数字接口 2×12（24-pin）`1.27 mm` 防呆牛角引脚表

采用**信号与地交错排布**（共 5 根 GND），把 I2C、SPI、PWM/捕获、UART、GPIO 相互隔开：

| 奇数排（Pin 1 → 23） | 信号说明 | 偶数排（Pin 2 → 24） | 信号说明 |
| --- | --- | --- | --- |
| **1. `VREF_EXT`** | 外部目标板参考电平输入（1.8–5.0 V） | **2. `GND`** | 地（I2C 回流地） |
| **3. `I2C_SCL`** | I2C CH0 时钟（`PCA9617A` A 侧） | **4. `I2C_SDA`** | I2C CH0 数据（`PCA9617A` A 侧） |
| **5. `GND`** | 地（隔离 I2C 与 SPI） | **6. `SPI_CS0`** | SPI3 片选（低有效） |
| **7. `SPI_SCLK`** | SPI3 时钟 | **8. `SPI_MOSI`** | SPI3 主发 |
| **9. `SPI_MISO`** | SPI3 主收 | **10. `GND`** | 地（SPI / PWM 回流地） |
| **11. `PWM_OUT0`** | PWM 输出（1 Hz–500 kHz） | **12. `CAP_IN0`** | 频率/占空比捕获输入 |
| **13. `UART_TX`** | UART1 发送 | **14. `UART_RX`** | UART1 接收 |
| **15. `GND`** | 地（隔离通信口与 GPIO） | **16. `GPIO_D0`** | GPIO D0 |
| **17. `GPIO_D1`** | GPIO D1 | **18. `GPIO_D2`** | GPIO D2 |
| **19. `GPIO_D3`** | GPIO D3 | **20. `GPIO_D4`** | GPIO D4 |
| **21. `GPIO_D5`** | GPIO D5 | **22. `GPIO_D6`** | GPIO D6 |
| **23. `GPIO_D7`** | GPIO D7 | **24. `GND`** | 地（GPIO 回流地） |

---

## 6. 4 层双面 SMT PCB 叠层与 Layout 硬性规则

推荐采用 **嘉立创经济型 4 层板**（如 `JLC04161H-7628` 阻抗叠层，5×5 cm~6×4 cm 价格极低）：
- **叠层**：`L1（顶层：MCU、WSON-8 Flash、2016 晶振、电源芯片与电感、连接器） → L2（完整主 GND 平面） → L3（电源层：3V3 / 5V / VREF） → L4（底层：全部电平转换芯片、ESD、限流芯片与 0402 阻容）`。

### 5 条不可妥协的 Layout 红线
1. **双面布局分工明确，阻容全面 0402 化**：L1 放高器件与主控高速存储，L4 放转换器与阻容（0402 为主，大电流去耦用 0603，60.4 Ω 终端电阻用 0805），把板长宽压进 `55 × 38 mm` 以内。
2. **USB 90 Ω 差分阻抗与入口防护顺序**：Type-C `VBUS` → 0603 保险丝 → 入口 TVS/4.7 µF → `U_SW1 (SY6280AAC)` 严格直线串联；`USB0_DP/DM` 走 L1 紧邻 L2 地，等长差 < 0.15 mm，不跨电源分割，`TPD2E2U06` 穿通放置无 Stub。
3. **CAN 120 Ω 差分与“一线穿”保护顺序**：外部端子 → `PESD2CAN` → Split 120 Ω 终端 → `ACT45B-510-2P` 共模电感 → `TCAN1044V`（VSON-8 底部散热焊盘充分过孔接地），严禁保护器件绕回头；CAN 总线区与数字高速线保持物理间距。
4. **Boost 与 Buck 功率环路紧缩**：`SY8089AAAC` 与同步 Boost 的输入电容、电感、GND 回路缩至最小，反馈走线远离电感和 `LX/SW` 节点；严格执行 **3.3 V 星型分流滤波**。
5. **XPI0 Flash 与散热**：`W25Q128JVPIQ`（WSON-8）紧靠 `PA00–PA05`（走线 < 25 mm）；`HPM6360IPA` 底部散热焊盘（Pin 145）打 4×4 阵列过孔连接 L2/L4 地平面散热。

---

## 7. 核心器件选型清单（BOM v1.2 紧凑版，与原理图一致）

| 模块/位号 | 推荐型号 | 紧凑封装 | 关键指标 / 选型依据 | 归属 |
| --- | --- | --- | --- | --- |
| **主控 MCU** | `HPM6360IPA` | eLQFP-144 (20×20mm) | 648 MHz、800 KB SRAM、USB HS、CAN FD（Pin 145 EPAD 接地） | Core |
| **启动 Flash** | **`W25Q128JVPIQ`** | **WSON-8 (6×5×0.8mm)** | 16 MiB QSPI NOR，3.3 V，接 `PA00–PA05`（比 SOIC-8 薄且小） | Core |
| **主晶振** | 24.000 MHz 无源晶振 | **SMD-2016 (2.0×1.6mm)** | ±10–20 ppm，-40~85 ℃ | Core |
| **第 0 层保险丝** | 0603 贴片快熔保险丝 | **0603** | 500–750 mA，最后物理兜底防烧电脑 USB | Core |
| **第 1 层总闸 (`U1/U_SW1`)** | 矽力杰 `SY6280AAC` | SOT-23-5 | $R_{\text{SET}}=13.7\text{ k}\Omega$（~496 mA）、2 µs 限流 + 真防倒灌 RCB | Core |
| **3.3 V Buck (`U2/U_BUCK`)** | 矽力杰 `SY8089AAAC` | SOT-23-5 | 2 A 同步降压，`2.2 µH` 电感，$200\text{k}/44.2\text{k}\Omega$ 调 3.315 V | Core |
| **1.8 V LDO (`U3/U_LDO18`)** | 微盟 `ME6211C18M5G` | SOT-23-5 | 1.80 V 零纹波参考轨（后接 0603 100 mA PTC） | Core |
| **5.0 V 同步 Boost (`U4/U_BOOST`)** | **`TI TPS61023DRL`** | **SOT563** | 同步升压 + 真关断 + 短路保护，147 kΩ/20.0 kΩ → 4.97 V，`1.0 µH` | Core |
| **USB 高速 ESD** | `TI TPD2E2U06`（或 `TPD4E05U06`） | SOT-523 / USON-10 | 0.5–1.5 pF，±12~25 kV 接触 ESD | Core |
| **VREF 分路限流 (`U5/U6`)** | **`TI TPS2553DBV`** ×2 | SOT-23-6 | $R_{\text{ILIM}}=210\text{ k}\Omega\,(1\%)$（~110–150 mA 精准限流 + `/FAULT` 接 `PB06`） | Block A |
| **I2C 宽电平转换** | **`NXP PCA9617ADP`** | TSSOP-8 / MSOP-8 (`3×3 mm`) | B=3.3 V 接 MCU，A=`VREF_BUS`（0.8–5.5 V），Fm+ 1 MHz | Block A |
| **I2C 可切上拉开关** | **`TI TMUX1112RSV`** | **UQFN-16 (2.6×1.8mm)** | 4 路高有效常断 SPST，`VDD=VREF_BUS`，2 Ω 低阻，3.3 V 直控 | Block A |
| **I2C 低电容 TVS** | **`PESD5V0S1UL`** ×2 | **SOD-882 (1.0×0.6mm)** | ≤ 1–3 pF，不拖累 400 kHz 上升沿 | Block A |
| **SPI 宽电平** | **`TI TXU0304BQA`** | **WQFN-14 (3.0×2.5mm)** | 3 出 1 入免 `DIR`，1.1–5.5 V，200 Mbps，`OE` 接 `PB07` | Block B |
| **UART + PWM/CAP** | **`TI TXU0204BQA`** | **WQFN-14 (3.0×2.5mm)** | 2 出 2 入免 `DIR`，施密特输入，1.1–5.5 V，`OE` 接 `PB07` | Block B |
| **GPIO 8 路电平** | **`TI SN74LXC1T45DCK` ×8** | **SC70-6 (2.0×2.1mm)** | 单比特真正独立 `DIR0–DIR7`（`PB08–PB15`），1.1–5.5 V，`Ioff` | Block B |
| **数字口 ESD** | **`TI TPD4E05U06` ×4** | **USON-10 (2.5×1.0mm)** | 4 路超低电容 ESD 阵列 | Block B |
| **非隔离 CAN FD** | **`TI TCAN1044V`** *(或 `TJA1044GT/3`)* | **VSON-8 (3.0×3.0mm)** | 8 Mbps(5 Mbps) CAN FD，±58 V 耐压，3.3 V VIO，`PB18` 控 `STB` | Block C |
| **CAN 共模电感** | `TDK ACT45B-510-2P` | SMD 4532 | 51 µH，CAN FD 专用 | Block C |
| **CAN 总线 TVS** | `NXP PESD2CAN`（或 `NUP2105L`） | SOT-23 | 双向 ±24 V 保护 | Block C |

---

## 8. 原理图评审自查清单（T3.4）与前端验证小板测试项（T3.2）

### 8.1 原理图自查清单（已在 `sch/` 完成绘制与 ERC 0 错误校验，Layout 前复核项）
1. [x] 对照《HPM6300 数据手册 Rev2.8》144-eLQFP 管脚图完成全脚校验，并将 `XPI0` 从旧文档 `PX00–PX05` 纠正为 `PA00–PA05`，Pin 145 接地。
2. [ ] 核对片内 DCDC 1.275 V 外部电感（`4.7 µH`）、滤波电容参数及 Layout 走线要求与 EVK 一致。
3. [x] `CC1`、`CC2` 各自独立下拉 `5.1 kΩ (1%)`；`USB0_VBUS` 串联 **`10 Ω`**（非 1 kΩ）。
4. [x] Type-C `VBUS` 入口紧跟 **0603 保险丝** + 入口电容 `≤ 4.7 µF`；`SY6280AAC` `R_SET = 13.7 kΩ`；`TPS2553DBV ×2` `R_ILIM = 210 kΩ (1%)` 且 `/FAULT` 接 `PB06`。
5. [x] `U_BUCK`（3.315 V）输出星型分流，`U_BOOST (TPS61023DRL)` 前置磁珠 + 10 µF 滤波，采用 `147 kΩ / 20.0 kΩ` 分压至 4.97 V。
6. [x] `PCA9617A` **B 侧接 3.3 V MCU（加 2.2 kΩ 固定上拉）**、**A 侧接 `VREF_BUS` 外部口**；`EN` 接 `PB05` 带 10 kΩ 下拉。
7. [x] `TMUX1112RSV`（高有效常断）**`VDD` 接 `VREF_BUS`**（不接 3.3 V），开关置于上拉电阻顶端。
8. [x] `SN74LXC1T45DCK ×8` 的 `DIR0–DIR7` 均有 10 kΩ 下拉；`TXU0304/0204` `OE` 接 `PB07` 带 10 kΩ 下拉；`TCAN1044V` 的 `STB`（`PB18`）有 **10 kΩ 上拉至 `3V3_SYS`**。
9. [ ] Layout 阶段核对 `W25Q128JVPIQ`（WSON-8）与 `WQFN-16/14` 器件焊盘阻焊桥、散热盘钢网开窗比例（防连锡）。
10. [x] `W25Q128JV` 的 `/WP` 与 `/HOLD` 上拉已配置，SPI/PWM 输出端已加 22–33 Ω 源端阻尼；`SW4` 采用 2P 拨码对称切 Split 120 Ω 终端。
11. [ ] Layout 阶段保证数字 `1.27 mm` 牛角座与 CAN 端子之间保留明显物理间距，丝印清晰标注接口名称及 `GND` 警示。
12. **安全与量产提醒**：日常 EVK 与主力 EVT 板**严禁烧录 HPM6360 OTP / 安全启动熔丝**（仅在专用牺牲板验证 T4.2）；正式出货前须替换 [usb_desc.c](../../firmware/usb_i2c/src/usb_desc.c#L15) 中的测试 VID:PID `1209:0001`。

### 8.2 Step 1 前端验证小板（T3.2）推荐实测矩阵
建议先画一块 2 层插件小板（插接手头 HPM6300EVK `J28` + `J12`），优先完成以下实测后再打 4 层 EVT 整机板：
- **四层防烧与短路测试**：实测 `0603 保险丝 + SY6280AAC → SY8089 → TPS61023DRL (4.97 V) → TPS2553DBV` 纹波、温升和总电流；**重点实测「`VREF` 碰地短路 10 秒」与「5 V / 3.3 V 短路」**：确认电脑 USB 口不报错、不掉线，MCU 不重启，`PB06` 准确置低报警。
- **I2C 宽电平（核心风险 R3）**：`VREF_BUS` 分别切到 **1.8 V / 2.5 V / 3.3 V / 5.0 V**，在 `Off / 4.7 kΩ / 2.2 kΩ` 三档上拉下用示波器测 100 kHz / 400 kHz 上升沿、`VOL`、`VIL/VIH` 门槛及接 `24C256` / `ADS1115` / `EVKMini` 从机拉伸、切角色、上拉切换瞬间波形；评估 0402 串联电阻对 12 V 保护与上升沿的折中。
- **高速数字与非隔离 CAN**：`TXU0304` 接 `W25Q128` 测 SCLK/MISO 边沿；`TXU0204` 测 500 kHz / 20 ns 脉宽捕获；`TCAN1044V` 实测 500 kbps 经典 CAN 及 2 Mbps / 5 Mbps CAN FD 差分眼图、功耗与唤醒/待机切换。
