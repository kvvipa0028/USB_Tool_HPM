# 多功能 USB 总线工具（HPM6360 / HPM6260）

基于 HPM6360（HPM6300EVK，RISC-V 裸机）与 HPM6260（单核 RISC-V 600 MHz）的双目标单固件多功能 USB 2.0 高速总线工具，覆盖 I2C、SPI、PWM / 频率捕获、GPIO、UART1 与本机 USB Bootloader 升级，配套全 Rust 上位机（egui GUI）与 CLI（`usb-i2c`）。

## 当前实现边界

- **主固件**：`firmware/usb_i2c`（单一固件承载全部总线；PING 协议版本 `2`，标识 `usb_i2c 0.7 (HPM6360)` / `usb_i2c 0.7 (HPM6260)`，台架测试 VID:PID `1209:0001`，产品字符串 `usb_i2c`，USB 接口字符串 `USB I2C bridge (HPM6360)` / `(HPM6260)`）。旧协议 v1 已不再支持。
- **支持的目标芯片**：`hpm6360`（`BOARD=hpm6300evk` 或 `hpm6360`，`target_id=1`）与 `hpm6260`（`BOARD=hpm6260`，`target_id=2`；已完成交叉编译与离线/原生回归，实板验证待进行）。
- **已接入真实 USB**：
  - I2C CH0（10–400 kHz 主/从、256 B 寄存器表/CAS、扫描、总线恢复；CH1 与双端口 batch 已移除）与专用 `PZ06` INT 触发自动读取 / 触摸屏坐标监测（`0x1B–0x1F`，GT911 / FT5x06 / CST816 / 自定义；交叉编译、C/Rust 单测及离线模型已通，实板接触摸屏待验证）
  - EEPROM 工具（24C16 / 24C256 已有实板验证）、AD 记录（ADS101x / ADS111x，ADS1115 已有实板验证）
  - SPI3 单片选全双工 + 外接 W25Q128 Flash、PWM 输出与频率/占空比捕获（1 Hz–500 kHz）
  - GPIO（`0x50–0x53`，J28 8 路引脚输入/输出与上拉/下拉）与 UART1（`0x58–0x5E`，`PC24/PC25`，1200–2000000 bit/s，4 KiB RX 环形缓冲）
  - 本机 USB Bootloader 升级原型（`firmware/bootloader` + `0x60–0x66`，Ed25519 验签 + XPI0 Slot A/B/C + 3 次未确认自动回滚 + `usb-i2c boot`，已在 EVK 完成实板升级与自动回滚验证；仅限非量产测试密钥）
  - C / Python SDK：`host/crates/sdk-c/`（`usb-bustool-c` `cdylib` + C99 头文件）与 `host/crates/sdk-py/`（`usb-bustool` 纯 Python `ctypes` 封装）
- **仅本地演示（不走 USB）**：LIN、未连接或离线模型时的 UART/GPIO 演示模式。
- **尚未交付**：自研硬件与宽电平/可切换上拉前端（EVK 返回 `Unsupported`）、HPM6360 量产安全启动 OTP 烧录与防克隆。

## 当前桌面台架硬件

当前手头可用的真实硬件只有以下 5 样，不要默认存在 EVKMini（已损坏）、自研前端板或实体 Windows x64 测试机：

- **主控板**：HPM6300EVK（烧录走板载 FT2232，业务通信走 **USB0**，3.3 V 逻辑直连）
- **仪器与外设**：LA2016 逻辑分析仪、ADS1115、W25Q128、24C256

### HPM6300EVK 引脚与硬件资源

| 功能 | 外设与资源 | 引脚 / 连接器 |
| --- | --- | --- |
| I2C CH0 | `I2C0`（仅 CH0） | SCL `PC13 / J28[13]`，SDA `PC14 / J28[15]` |
| I2C INT | `GPIO0` Port Z (`IRQn_GPIO0_Z`) | `PZ06 / J28[8]`（专用中断触发自动读 I2C） |
| SPI / Flash | `SPI3` + 独占 HDMA CH0(RX)/CH1(TX) | SCLK `PC20 / J28[23]`，MOSI `PC21 / J28[19]`，MISO `PC19 / J28[21]`，CS0 `PC18 / J28[24]` |
| PWM / 捕获 | `GPTMR2` CH1(输出) / CH0(捕获) | PWM `PC09 / J28[12]`，捕获 `PC06 / J28[40]` |
| GPIO | `GPIO0`（D0–D7，共 8 路） | `PA07/J28[11]`、`PA24/J28[16]`、`PC08/J28[35]`、`PC10/J28[38]`、`PC11/J28[27]`、`PC12/J28[28]`、`PC26/J28[18]`、`PC27/J28[22]` |
| UART | `UART1`（4096 B RX 环形队列） | TXD `PC24`，RXD `PC25` |

中断优先级（默认开启 PLIC 抢占嵌套）：USB = 1，I2C0 / GPTMR2 / UART1 / GPIO0_Z = 2。

## 仓库目录与必读文档

- `firmware/usb_i2c/`：主产品固件（`app`、`usb_speed`、`i2c_proto`、`slave_proto` 均为历史原型，非主产品固件）；`firmware/bootloader/`：USB Bootloader 引导固件（Slot A/B/C + Ed25519 验签，区分 `target_id=1 HPM6360` / `2 HPM6260`）
- `firmware/boards/common/`：HPM6360 / HPM6260 共享板级硬件适配（`i2c_board.c`、`multibus_board.c`、`io_board.c`、`boot_board.c`）
- `firmware/sdk_boards/hpm6260/`：HPM6260 单核 SDK 板级定义
- `firmware/common/`：可在 PC 宿主编译单测的纯 C 逻辑（时序、寄存器表、总线恢复、PWM 捕获）
- `firmware/tests/`：C 原生回归与协议测试
- `host/crates/usb-i2c/`：Rust 核心库、CLI 与实板示例；`host/crates/gui/`：egui 上位机；`host/crates/sdk-c/`：C99 共享库；`host/crates/sdk-py/`：Python `ctypes` 封装
- `tools/hil/`：离线 CLI 回归与实板脚本

改动对应模块前先查阅权威文档：

| 主题 | 文档 |
| --- | --- |
| USB 协议与命令号 | `docs/usb/usb-protocol.md`、`docs/usb/bootloader-upgrade.md`、`docs/i2c/control-protocol-v1.md` |
| I2C / EEPROM / AD / INT 触控 | `docs/i2c/i2c-scope.md`、`docs/i2c/control-validation.md`、`docs/i2c/eeprom-gui.md`、`docs/i2c/ads1115.md`、`docs/i2c/int-touch.md` |
| SPI / PWM / Flash | `docs/spi-pwm/multibus.md`、`docs/spi-pwm/pwm-frequency-capture.md` |
| GUI 边界与 Windows 驱动 | `host/crates/gui/UI_MERGE_NOTES.md`、`docs/usb/windows-winusb.md`、`docs/usb/host-reliability.md` |

## 环境、构建与烧录

工具链安装在仓库外 `~/hpm/`：HPM SDK v1.13.0、`toolchain/`（Intel 版 `riscv32-unknown-elf-gcc`，在 macOS Rosetta 下运行，dylib 指向 `~/hpm/libdeps/lib`，**切勿移动或删除**）、`openocd/`（HPM 分支，依赖 `brew install libftdi libusb hidapi`）。

```sh
# 1. 推荐：按型号一键构建（自动隔离 build-<mcu> 目录与 usb_i2c_<mcu>.elf/.bin 产物名）
tools/build_firmware.sh hpm6360 app   # 或 slot / bootloader / all
tools/build_firmware.sh hpm6260 app   # 或 slot / bootloader / all

# 2. 手工 CMake 构建示例（性能相关务必加 release）
source tools/env.sh
cmake -S firmware/usb_i2c -B firmware/usb_i2c/build-hpm6360 -GNinja \
  -DBOARD=hpm6300evk -DHPM_BUILD_TYPE=flash_xip -DCMAKE_BUILD_TYPE=release
cmake --build firmware/usb_i2c/build-hpm6360

cmake -S firmware/usb_i2c -B firmware/usb_i2c/build-hpm6260 -GNinja \
  -DBOARD=hpm6260 -DHPM_BUILD_TYPE=flash_xip -DCMAKE_BUILD_TYPE=release
cmake --build firmware/usb_i2c/build-hpm6260

# 3. 通过 OpenOCD 烧录（会校验 --target 与 ELF 路径中的型号）
tools/flash.sh --target hpm6360 firmware/usb_i2c/build-hpm6360/output/usb_i2c_hpm6360.elf
tools/flash.sh --target hpm6260 firmware/usb_i2c/build-hpm6260/output/usb_i2c_hpm6260.elf
```

### 构建与硬件踩坑备忘

- **必须传 `-DCMAKE_BUILD_TYPE=release`**：HPM SDK 默认按 `-O0` 构建，CPU 密集路径实测慢约 3.5 倍。
- **宿主机环境变量污染**：若交叉编译被本机头/库路径污染，在构建子进程中清空 `CPATH`、`C_INCLUDE_PATH`、`CPLUS_INCLUDE_PATH`、`LIBRARY_PATH`、`SDKROOT`。
- **禁止直接修改 `~/hpm/hpm_sdk`**：CherryUSB MS OS 1.0/2.0 双路径修复通过 `firmware/usb_i2c/cmake/cherryusb_msos.cmake` 在构建期打补丁，不得直接改外部 SDK。
- **I2C 补偿宏**：`BRIDGE_I2C_FEEDBACK_DELAY_NS` 默认为 `0`；报告中的 `250` 仅针对特定 3.3 V / 10 kΩ 上拉台架标定，不作为默认推广值。
- **无串口读内存（JTAG）**：`openocd ... -c init -c halt -c "mdw <addr> <n>" -c resume -c shutdown`（地址用 `riscv32-unknown-elf-nm` 查）；每条命令必须单独 `-c`，`halt` 后拼在同一 `-c` 内不会执行。
- **HPM I2C 从机硬件特性**：开启 `BYTERECV` 中断会关闭硬件自动 ACK（SDK 的 `i2c_enable_auto_ack()` 实际就是置位 `BYTERECV`），从机必须对每字节手动调用 `i2c_respond_ack()`，否则会在首字节后拉死 SCL。

## 验证命令（与 CI 对齐）

CI 见 `.github/workflows/host.yml`。改固件跑第 1 组，改 Host/GUI 跑第 2 组，改协议两组都跑：

```sh
# 1. 固件 C 原生单测（严格告警 + ASan/UBSan；已 source tools/env.sh 时会自动额外跑 usb_descriptors）
cmake -S firmware/tests -B build/firmware-native -G Ninja
cmake --build build/firmware-native
ctest --test-dir build/firmware-native --output-on-failure

# 2. Host Rust（需 Rust stable >= 1.95）与离线 HIL 回归
cd host
cargo test --workspace --all-targets --locked
cargo clippy -p usb-i2c -p usb-i2c-gui -p usb-bustool-c --all-targets --locked -- -D warnings
cargo build --workspace --release --locked
cargo check --workspace --all-targets --locked --target x86_64-pc-windows-msvc  # 仅证明编译
python3 -m unittest discover -s ../tools/hil -p 'test_*.py'
python3 ../tools/hil/run.py --mode offline --cli target/release/usb-i2c --report target/p0-offline.json
```

- **GUI 中文字体子集**：凡是在 `host/crates/gui/src/` 中新增了中文字符，必须运行 `host/crates/gui/assets/fonts/subset.sh` 重新裁剪 `NotoSansSC-UI.otf`，否则 `fonts::tests::subset_covers_ui_text` 会失败。
- 改动 `tools/siggen` 时，同步运行 `cmake -S tools/siggen/tests -B build/siggen-native -G Ninja && cmake --build build/siggen-native && ctest --test-dir build/siggen-native --output-on-failure`。

## 架构与编码约束

- **硬件边界隔离**：板级外设操作封装在 `firmware/boards/common/*_board.c` 和 `*_hw.h` 后，保证协议解析与核心状态机可在 PC 上通过 `firmware/tests` 做假硬件回归。
- **协议与向量对齐**：修改 USB 报文格式时，同步更新两端编解码测试，保持 C 与 Rust 逐字节一致。
- **单桥独占与禁止盲目重试**：CLI 与 GUI 不能同时占用同一设备 USB 接口；USB 错误、超时或断连后直接废弃会话，对有副作用的写入/配置/擦除/刷写操作**绝不自动重放**，必须明确报告「结果未知」。
- **演示与真实隔离**：严禁把模拟/演示数据伪装成真实硬件读数。

## 协作、安全与证据规范

- **回复风格（默认中文 + ELI5）**：与用户沟通使用中文，采用 **ELI5（大白话、通俗直白、少堆行话）** 讲清楚“为什么这么做、改了什么、有什么风险”；代码、命令、标识符和文档里的技术事实保持精确。
- **证据诚实原则**：严格区分「编译通过」「原生/Host 单测」「离线模型」「片内回环」「实板功能」「仪器波形」「Windows 实体机」，绝不把上游单测、交叉编译或模拟结果写成真机通过。
- **高风险操作前必须获得明确确认**：破坏性 EEPROM/Flash 写入，以及不可逆的 HPM6360 OTP / 安全启动烧录（**日常 EVK 严禁烧录 OTP**）前，必须先经用户明确批准。
- **敏感内容不得入库**：私人密钥、内部规划及未脱敏个人环境信息绝不提交 Git，也不得写入普通日志或报告。
