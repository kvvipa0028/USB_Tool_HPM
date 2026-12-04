# USB 转 I2C 接口设备

基于 HPM6300EVK（HPM6360）的 USB 桥原型，提供 Rust 库、CLI（`usb-i2c`）和桌面上位机（`usb-i2c-gui`）。I2C 本期只验收 **CH0，10–400 kHz**；CH1 和双端口批次已移除，更高频率仅预留。USB v2 固件还支持 SPI、PWM / 频率捕获、外接 W25Q128、GPIO、UART1 与本机 USB Bootloader 升级。完整产品验收仍为 **PARTIAL**。

## 当前支持

| 功能 | 可用能力与验证边界 |
| --- | --- |
| I2C CH0 | 支持 7 位地址、读、写、重复 START 写后读（单笔读、写各最多 256 B）、扫描、总线恢复、主从角色切换、256 B 从机寄存器表及批量命令序列（FR-MST-09：GUI「命令序列」页签 + CLI `usb-i2c seq` + JSON 导入导出，支持写/读/写后读/延时与循环）。主机传输、命令序列和 USB 侧表读写/CAS 已有实板/离线证据；当前 USB 桥在外部 master 下的从机流量和服务时限仍待验收。[I2C 范围与证据](docs/i2c/i2c-scope.md) |
| EEPROM | 真实设备页支持读、写、校验、文件导入和导出。24C16、24C256 已实测；24C256 覆盖 32 KiB 原生 macOS GUI 导入、按页停止、恢复和 BIN / JSON 导出。其余预设仅有 Host 验证。[EEPROM 工具](docs/i2c/eeprom-gui.md) |
| AD 记录 | 通过 I2C 访问 ADS1013/1014/1015、ADS1113/1114/1115，支持寄存器读取、单次与连续采样、定时停止和 CSV。已实测 ADS1115 的通信及采集流程；模拟精度待测，其余型号未上板。[ADS101x / ADS111x](docs/i2c/ads1115.md) |
| SPI / Flash | SPI3 单片选、Mode 0–3、8-bit、1–480 B 全双工，支持 100 kHz–8 MHz 请求值，设备按分频返回配置 SCLK。外接 W25Q128 支持识别、读 BIN、擦除、编程、校验及受影响扇区备份。已有实板读回和擦写证据，SPI Mode 1/2、CS/SCLK 波形等仍待验收。[SPI 与 Flash 使用说明](docs/spi-pwm/multibus.md) |
| PWM / 频率捕获 | 两者可独立启停，范围 **1 Hz–500 kHz**；输出支持小数频率，捕获显示最近的有效周期和占空比。已验证 PC09 → PC06 回环及租约到期停止；扩展范围的绝对精度、独立异步输入仍待仪器验收。[PWM / 频率捕获](docs/spi-pwm/pwm-frequency-capture.md) |
| GPIO、UART1 | 已接入真实 USB（`0x50–0x53` GPIO J28 8 路引脚，`0x58–0x5E` UART1 `PC24/PC25` 收发与 4 KiB RX 缓冲），已在 EVK 完成环回与引脚电平实测；未连接或使用离线模型时保留本地演示视图。 |
| LIN | 当前页面为本地演示。数据留在本次窗口。[界面与后端边界](host/crates/gui/UI_MERGE_NOTES.md) |
| C / Python SDK | 已实现 `host/crates/sdk-c/`（`usb-bustool-c` `cdylib` + C99 `usb_bustool.h`）与 `host/crates/sdk-py/`（`usb-bustool` 纯 Python `ctypes` 封装 + HIL 适配器），已完成离线与 EVK 实板只读/环回全链路验证。 |
| 本机 USB Bootloader 升级 | 原型已落地并移入「存储与升级 → 本机升级」：`firmware/bootloader` + `0x60–0x66` + Ed25519 验签 + XPI0 Slot A/B/C + 3 次未确认自动回滚 + CLI `usb-i2c boot` + GUI 本机升级页，已在 EVK 完成签包升级与 3 次自动回滚实板验证。**仅限非量产测试密钥，严禁日常 EVK 烧录量产 OTP。**[升级设计](docs/usb/bootloader-upgrade.md) |
| 产品电气前端与量产 OTP | 尚未交付。EVK 以 3.3 V 逻辑直连验证，产品前端控制返回 `Unsupported`；HPM6360 量产安全启动 OTP 烧录与防克隆未执行。 |

GUI 在提交前校验 I2C、SPI 时钟和 PWM 频率、占空比、捕获超时等参数，非法输入会显示提示并禁用对应操作。输入框的可配置范围以设备能力为准，实板验收范围以对应测试报告为准。

## 快速开始

### 构建上位机

需要 Rust stable 1.95 或更新版本、图形环境，以及平台的原生构建工具（macOS：Xcode Command Line Tools；Windows：MSVC）。Host 构建不依赖 HPM SDK。从仓库根目录运行：

```sh
cd host
cargo build --workspace --release --locked
```

在 `host/` 下运行 `./target/release/usb-i2c-gui`（macOS / Linux）或 `.\target\release\usb-i2c-gui.exe`（Windows PowerShell）。窗口标题为「USB-I2C」。仓库当前提供源码构建，没有 macOS `.app` 或 Windows 安装包。

### 无硬件：运行离线模型

在 GUI 的「设备连接」页点击「连接离线测试设备」，即可练习 CH0 配置、扫描和读写。也可在 `host/` 下运行以下命令（Windows 使用 `usb-i2c.exe`）：

```sh
./target/release/usb-i2c --offline --json info
./target/release/usb-i2c --offline scan
./target/release/usb-i2c --offline --speed-hz 400000 wr 0x50 4 00
```

离线 CH0 有一个 `0x50`、256 B 的 EEPROM 模型，首个写字节是偏移，数据可在表尾回绕。每次 CLI 调用或 GUI 重新连接都会创建新模型。GUI 的桥端从机表独立于这个外部 EEPROM 模型，需把 CH0 切到 Slave 后访问。模型不打开 USB，也不模拟 SCL 时序、拉伸或真实故障；EEPROM 专用工具、AD 记录和 SPI / PWM / Flash 设备页需连接真实硬件。

### 实板：构建并烧录 USB 桥

从仓库根目录执行。先准备 CMake、Ninja、HPM SDK v1.13.0、`riscv32-unknown-elf-gcc` 和 HPM 版 OpenOCD。工具链默认在 `~/hpm/`；路径不同时，在加载脚本前设置 `HPM_SDK_BASE`、`GNURISCV_TOOLCHAIN_PATH` 和 `HPM_OPENOCD_BIN`。macOS Rosetta 环境和多板烧录定位见 [AGENTS.md](AGENTS.md)。

```sh
# 方式一：按芯片型号一键构建（推荐，自动分目录与命名输出）
tools/build_firmware.sh hpm6360 app   # 生成 build-hpm6360/output/usb_i2c_hpm6360.{elf,bin}
tools/build_firmware.sh hpm6260 app   # 生成 build-hpm6260/output/usb_i2c_hpm6260.{elf,bin}

# 方式二：手工 CMake 构建（HPM6360 为例，HPM6260 改为 -DBOARD=hpm6260）
source tools/env.sh
cmake -S firmware/usb_i2c -B firmware/usb_i2c/build-hpm6360 -GNinja \
  -DBOARD=hpm6300evk -DHPM_BUILD_TYPE=flash_xip -DCMAKE_BUILD_TYPE=release
cmake --build firmware/usb_i2c/build-hpm6360

# 烧录（--target 可自动核对或从路径识别型号）
tools/flash.sh --target hpm6360 firmware/usb_i2c/build-hpm6360/output/usb_i2c_hpm6360.elf
tools/flash.sh --target hpm6260 firmware/usb_i2c/build-hpm6260/output/usb_i2c_hpm6260.elf
```

新构建默认 `BRIDGE_I2C_FEEDBACK_DELAY_NS=0`。报告中的 250 ns 补偿是对特定 3.3 V、模块 10 kΩ 上拉台架的标定；复现条件与频率数据见 [I2C 范围与证据](docs/i2c/i2c-scope.md)。

### 实板：连接并检查 CH0

1. 烧录使用板载 FT2232；运行时将 HPM6360 的 **USB0** 接口通过数据线连到电脑。
2. 连接目标从机：**J28[13] / PC13 = SCL，J28[15] / PC14 = SDA**。两端共地，核对目标供电、逻辑电平和上拉。
3. 在 `host/` 下运行以下命令，依次确认枚举、USB 会话和目标从机应答。也可在 GUI「设备连接」页刷新并连接，然后进入 I2C 主机页。

```sh
./target/release/usb-i2c list
./target/release/usb-i2c ping
./target/release/usb-i2c scan
# 以下命令以寄存器指针为单字节的 0x50 从机为例
./target/release/usb-i2c --speed-hz 100000 wr 0x50 16 00
```

`ping` 验证 USB 桥会话及协议版本。当前 Host 要求 PING v2，旧 v1 固件需要升级。`wr` 示例先写偏移 `0x00`，再发重复 START 读取 16 字节。纯读用 `read`，纯写用 `write`；请按目标器件协议填写地址、长度和 HEX 数据。完整参数见 `usb-i2c --help` 和 [控制 CLI 合同](docs/i2c/control-cli-test-plan.md)。

- **未枚举**：检查 USB0 数据线和固件。桥的测试 VID:PID 为 `1209:0001`，产品字符串为 `usb_i2c`；`firmware/app` 与 `firmware/usb_speed` 都不是桥固件。
- **枚举后打不开**：检查 USB 接口是否已被另一个进程占用，CLI 与 GUI 一次只用一个。Linux 还需当前用户有权限 claim 接口；Windows 自动绑定与排查见 [WinUSB 说明](docs/usb/windows-winusb.md)。
- **USB 正常、I2C 返回 NACK**：核对目标 7 位地址、供电、上拉及 SCL/SDA 接线。
- **USB 传输错误后需要重连**：失败的写入可能已执行；程序不自动重发。重连后先检查器件状态，再决定是否重做操作。[会话与失败处理](docs/usb/host-reliability.md)

SSD1306 只用作台架从设备。点亮与写文字使用独立 Host 示例：在 `host/` 下运行 `cargo run --release --locked -p usb-i2c --example ssd1306_text`。GUI 提供通用 I2C 操作；示例所需接线见 [SSD1306 台架说明](docs/i2c/ssd1306.md)。

## 验证与证据

在 `host/` 下执行 Host 回归和离线 CLI 检查：

```sh
cargo test --workspace --all-targets --locked
cargo clippy -p usb-i2c -p usb-i2c-gui -p usb-bustool-c --all-targets --locked -- -D warnings
cargo build -p usb-bustool-c --locked
python3 -m unittest discover -s crates/sdk-py/tests -p 'test_*.py'
python3 ../tools/hil/run.py --mode offline --cli target/release/usb-i2c --report target/p0-offline.json
```

从仓库根目录执行 C 原生回归，无需开发板。基础用例无需 HPM SDK；USB 描述符用例需要 CherryUSB 源码，可通过 `HPM_SDK_BASE` 或 CMake 的 `CHERRYUSB_ROOT` 指定：

```sh
cmake -S firmware/tests -B build/firmware-native -G Ninja
cmake --build build/firmware-native
ctest --test-dir build/firmware-native --output-on-failure
```

[CI](.github/workflows/host.yml) 运行 Host 测试、离线 CLI 和固件原生测试，不连接台架。Windows 后端交叉编译可在已安装目标的环境中，从 `host/` 执行 `cargo check --workspace --all-targets --locked --target x86_64-pc-windows-msvc`，结果只证明编译。

| 已有实板结果 | 待验证 |
| --- | --- |
| **I2C 主机**：EVKMini 参考从机已验证独立读回、请求 10 ms 拉伸和受控卡线恢复；24C16 / 24C256 在标定台架上六个频率点满足 ±5%，24C256 的 400 kHz 请求实测 392.910 kHz。 | 其他负载与未测频率、模拟边沿、实际拉伸和恢复波形；USB 桥从机的外部 master 流量与服务时限 |
| **USB / GUI**：macOS 和 Windows 11 ARM64 / Parallels 已验证通用 I2C 链路及复位后停止循环。Windows 固件描述符修复后已通过 WinUSB 自动绑定和 CLI / GUI 复测。[Windows 记录](docs/usb/windows-winusb.md) | 全新 Win10/11 x64 实体机、I2C GUI 拔线时的界面行为、坏/迟到回复和 GUI 扫描取消 |
| **SPI / PWM / Flash** | 已有真实 SPI 读回、W25Q128 扇区作业及 PWM / 捕获 500 kHz 回环证据。[multibus 验证](docs/spi-pwm/multibus.md) | SPI 波形、Flash 故障注入及扩展范围的 PWM / 捕获外部精度 |
| **USB v2 稳定性** | High-Speed 实板完成原连接挂起唤醒、拔线重连、总线复位与 CLI 重启；I2C CH0、SPI、PWM 与捕获通过 C2-B05 回归。 | Full-Speed 实板完整长时间压力验证 |

T1.8 主机与 T1.9 从机使用独立固件，构建与复跑见 [AGENTS.md](AGENTS.md)。T1.9 的 100 kHz 通过、400 kHz 未通过且待重测，见 [原始测试记录](docs/i2c/T1.9-slave-test.md)。USB 吞吐测试需另烧录 `firmware/usb_speed`，使用 `usb-speed list/rx/tx`；仓库没有该测试的上板吞吐报告。

## 仓库结构与文档

```text
firmware/usb_i2c/        USB v2 桥固件（I2C、SPI、PWM / 捕获、GPIO、UART）
firmware/bootloader/     USB Bootloader 引导固件（HPM6360/HPM6260，Slot A/B/C + Ed25519 验签）
firmware/boards/common/  HPM6360 / HPM6260 共享板级 HAL（I2C、SPI、PWM、GPIO、UART、Flash）
firmware/sdk_boards/     自定义单核 HPM6260 SDK 板级包
firmware/common/         可在主机上测试的时序、寄存器表和恢复逻辑
firmware/tests/          C 原生回归
host/crates/usb-i2c/     Rust 库、CLI（含 boot 子命令）和台架示例
host/crates/gui/         egui / eframe 上位机
host/crates/sdk-c/       C99 共享库与头文件（usb-bustool-c）
host/crates/sdk-py/      Python ctypes SDK 与 HIL 适配器（usb_bustool）
host/crates/usb-speed/   USB 吞吐测试客户端，配合 firmware/usb_speed
tools/hil/               CLI 离线回归、实板测试与 Python SDK 多总线压测脚本（soak_multibus.py）
tools/siggen/            EVKMini 可编程 I2C 对端
docs/i2c/                I2C 协议、验收和器件操作
docs/spi-pwm/            SPI、PWM / 捕获及外接 Flash
docs/usb/                USB 协议、驱动绑定、会话和升级设计
```

| 查阅内容 | 文档 |
| --- | --- |
| USB 报文与兼容性 | 当前 PING 标识为 `usb_i2c 0.7 (HPM6360)` / `usb_i2c 0.7 (HPM6260)`，USB 桥协议版本为 2。`1209:0001` 为台架测试 VID:PID。[USB 协议](docs/usb/usb-protocol.md) · [Bootloader 升级](docs/usb/bootloader-upgrade.md) · [I2C 控制协议](docs/i2c/control-protocol-v1.md) · [HPM6260 说明](docs/boards/hpm6260.md) |
| I2C 复跑入口 | [测试计划](docs/i2c/test-plan.md) · [S3–S6 验收矩阵](docs/i2c/control-validation.md) · [EVKMini 可编程对端](docs/i2c/siggen-control-peer.md) |

## 许可

本仓库以 [MIT 许可证](LICENSE) 发布，Copyright (c) 2026 赵建智。上位机内置的 Noto Sans CJK SC 中文字体子集按 [SIL Open Font License 1.1](host/crates/gui/assets/fonts/OFL.txt) 授权。
