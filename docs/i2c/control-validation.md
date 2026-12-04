# S3–S6 控制实现与验收边界

已交付端口控制协议、CH0 单通道固件、Rust API、CLI、GUI 和测试入口。协议字段及一致性语义以 [control-protocol-v1.md](control-protocol-v1.md) 为准。2026-11-07 已用 HPM6360EVK + SSD1306 完成基础实机测试，并以 EVKMini 补齐主机已知数据读回、请求拉伸及受控卡线恢复的功能证据；完整验收仍为 PARTIAL。源码、Host/native 测试、target 编译和实机功能/波形测量分别记录，不再将当前项目统一标为“无 EVK”。

SSD1306 仅为 I2C 验证对端。下文 GUI 通过项指通用 I2C 操作，亮屏与文字显示属于独立 Host 示例的台架操作，不计为 GUI 功能。

2026-11-07 用户将本期范围调整为 **CH0 单通道、最高 400 kHz**。更高速率延期；2026-11-08 已按用户要求删除 CH1 和双端口批次实现。[范围说明](i2c-scope.md)区分当前实现与历史证据。

2026-11-08 增补 24C16 / 24C256 的数据、原生 GUI 和六档定点波形证据：当前 3.3 V／模块 10 kΩ 上拉及 250 ns 补偿构建均满足六档频率 ±5%；24C256 的 400 kHz 实测为 392.910 kHz。该结论不覆盖默认零补偿构建、其他负载或模拟边沿；拉伸与恢复故障波形仍待验证。

## 实现范围

| 步骤 | 已接入的软件路径 | 2026-11-07 基线及 11-08 主机增量 | 未完成的出口 |
| --- | --- | --- | --- |
| S3 | 独立主从角色/配置、每端口 256 B 从机表、PC 快照与 CAS、slave ISR、GUI 表读写 | 实板 M/M、M/S、S/M、S/S 空闲切换；PC 表读写、CAS 冲突、配置隔离和角色切换保表 | CH0 在 100k/400k 的外部 master 流量、忙时切换/offset、表服务期限和 IRQ WCET |
| S4 | 本期 10k–400k 主机时序配置、总期限/SCL 低段期限、probe/扫描、GPIO recovery | SSD1306 / EVKMini 数据与故障功能基线通过；新增 24C16 / 24C256 六档补偿频率、定点协议波形和整片比对通过 | 其他负载、自定义速率点、模拟边沿、10 ms 物理低段和卡线恢复波形；高速和双路不作为本期出口 |
| S5 | 能力/状态/配置 wire contract、Rust/CLI/GUI 入口；EVK 与 offline 显式 Unsupported | 实机与 GUI 明确 Unsupported，不提供有效 VREF | 原理图、PCB、BOM、ADC/GPIO/保护映射、1.8–5V、上拉、ESD、功耗，均未完成 |
| S6 | 配置草稿与回读分离、代次比较、表快照、扫描取消/部分结果、恢复状态、会话失效不重放 | macOS GUI 连接/写入/角色/表/扫描/恢复；Windows VM 修复绑定后连接/写入/扫描/恢复；两平台复位后失效、循环停止、重连不自动继续 | 全新 Windows x64；Windows GUI 角色/表/CAS；GUI 扫描取消、物理拔线、控制提交边界断连与迟到回复 |

11 月 7 日按用户确认修改通道数与速率适用范围，11 月 8 日完成 CH1/批次实现裁剪；仍适用的测试判据和历史测试结果不变，不将范围外项目改写为 PASS。C/Python SDK 和产品 Bootloader 不属于本轮实测范围。

## 模块和边界

- `firmware/usb_i2c/src/bridge_protocol.c`：生产报文解析、全帧/保留位/端口预检及退役 0x12 拒绝、控制分发与响应；native 测试直接编译此文件。
- `firmware/usb_i2c/src/i2c_port.c`：每端口主机状态机、slave ISR、角色/时序与表提交；native 寄存器替身测试直接编译此文件，不能证明寄存器的真实硅片行为。
- `firmware/common/`：时序、真实时间 deadline、表 active/mirror 一致性和 recovery；表复制在锁外，RESYNC 逐字节短锁，不在关 IRQ 区复制整表。
- `firmware/boards/evk/`：依据 SDK v1.13.0 的 EVK 映射；仅 CH0=I2C0 PC13/PC14，I2C3/PC11/PC12 映射和 ISR 已删除。未推断产品前端引脚。
- `host/crates/usb-i2c/src/control.rs`、`bridge/control.rs`、`device.rs`：严格 codec、typed status、能力限制、配置和表 CAS、失败会话作废；不将 USB 故障降级为 legacy 或 offline。
- `host/crates/gui/src/worker.rs`、`i2c/`：同一 worker 控制实际 backend，扫描取消标志独立于队列；断连后清除设备确认状态，旧草稿不自动下发。

`g_bridge_irq_lock_ticks_max` 只记录关 IRQ 后的锁内主体，未覆盖计时读取、统计更新和 restore 的完整开销，不能独立作为 IRQ WCET。上板应使用包围 disable 至 restore 全区间的 GPIO/trace 测量。

每笔 `0x11` 的速率覆盖不改变持久默认配置。表与代次在角色切换/USB 重连后保留，MCU reset 后归零；offline 新连接重建模型。外部 EEPROM 模型与设备从机表是两个不同对象。

## 可复现本地检查

从仓库根目录执行：

```sh
cmake -S firmware/tests -B /tmp/usb-i2c-native -G Ninja
cmake --build /tmp/usb-i2c-native
ctest --test-dir /tmp/usb-i2c-native --output-on-failure

source tools/env.sh
cmake -S firmware/usb_i2c -B firmware/usb_i2c/build -G Ninja \
  -DBOARD=hpm6300evk -DHPM_BUILD_TYPE=flash_xip -DCMAKE_BUILD_TYPE=release
cmake --build firmware/usb_i2c/build

cargo test --manifest-path host/Cargo.toml --workspace --all-targets --locked
cargo clippy --manifest-path host/Cargo.toml -p usb-i2c -p usb-i2c-gui \
  --all-targets --locked -- -D warnings
cargo build --manifest-path host/Cargo.toml --workspace --release --locked
python3 -m unittest discover -s tools/hil -p 'test_*.py'
python3 tools/hil/run.py --mode offline --cli host/target/release/usb-i2c \
  --report outputs/s3-s6-offline.json
```

C 测试启用严格警告和 ASan/UBSan。Host 测试覆盖生产 codec/session/worker/UI 行为；CLI 每次启动新模型，跨请求状态由同一 Device 会话的 Rust 测试验证，不伪造 CLI 跨进程持久化。`.github/workflows/host.yml` 同时运行 native C 与 macOS/Windows Host 检查。

Windows `cargo check --target x86_64-pc-windows-msvc` 只证明编译；在 ARM64 Windows VM 运行 x64 EXE 只能证明该兼容运行环境，不等于 x64 物理机或 VM 内原生编译。具体本轮测试计数和产物关联保存在本地验证报告中。

## S4 可控测试对端

`tools/siggen` 提供 EVKMini 上的 CDC 参考从机、可编程表、NACK、ACK 延迟和开漏卡线注入，用于给下面的 S3/S4 验收提供可控对端。`hold_sda_clocks 9 <timeout_us>` 在第 9 个 SCL 上升沿释放 SDA，并提供超时与取消保护，用于准备 S4-RECOVERY 的受控释放场景。命令、边界和操作顺序见 [siggen-control-peer.md](siggen-control-peer.md)。对端状态/计数是辅助证据，实际拉伸时长、ACK/NACK、释放延迟和恢复脉冲仍以逻辑分析仪为准。

```sh
cmake -S tools/siggen/tests -B /tmp/siggen-native -G Ninja
cmake --build /tmp/siggen-native
ctest --test-dir /tmp/siggen-native --output-on-failure

source tools/env.sh
cmake -S tools/siggen -B tools/siggen/build -G Ninja \
  -DBOARD=hpm6750evkmini -DHPM_BUILD_TYPE=flash_xip -DCMAKE_BUILD_TYPE=release
cmake --build tools/siggen/build
```

这些命令不烧录。连接前必须按对端文档核对实际引脚、电平、上拉及探针位置；本期只接 CH0，使用可控参考从机提供读回/故障条件；多地址扫描仍需已知多个应答地址。双路并发仅属于未来扩展。

## 上板验收矩阵与当前状态

2026-11-07 已使用 HPM6360EVK + SSD1306 对下列项目补充实机功能证据；初次 18 项严格验收为 10 PARTIAL、7 BLOCKED、1 FAIL；WinUSB 修复复测后，旧 18 项矩阵为 11 PARTIAL、7 BLOCKED、0 FAIL。本期单通道/400k 范围按下表重新判定适用性，不直接沿用旧总数。Windows 项仅当前 ARM64 VM 功能子集通过，全新 Win10/11 x64 待测；未将主机写 OLED 的结果替代从机、双路并发、波形或电气验收。

| ID | 设置与操作 | 通过条件与原始证据 | 2026-11-07 基线及 11-08 主机增量 |
| --- | --- | --- | --- |
| S3-ROLE | CH0 在 Master/Slave 间切换；空闲/忙时切换、地址及 100k/400k 速率改变 | 无需设备复位；忙时 Busy 且旧配置不变；切换保留表、offset 按合同归零 | PARTIAL：CH0 空闲切换/保表通过；外部忙时流量与 offset 未测；双路组合不适用 |
| S3-TABLE | PC 1/16/256 B 快照与片段写；外部随机写、回绕、短事务、重复 START、READ→WRITE | 快照对应单个 generation；PC 片段原子可见；CAS 冲突不提交；外部已预取字节允许旧版本，不能使用整笔读快照 oracle | PARTIAL：PC 读写/CAS/GUI 表比对通过；外部流量及并发提交未测 |
| S3-SERVICE | CH0 在 400 kHz 持续外部流量下反复 PC 读写 | 满足前提的非冲突请求 T_PC≤2000 us，不能反复 Busy 代替完成；记录服务耗时、完整 IRQ 锁区间和波形，核实 WCET | NOT_RUN：本轮 EVKMini 用作参考从机，未执行 DUT 从机的外部 master 流量；计时/IRQ 测量仍缺，双路/1 MHz 移出本期 |
| S4-SPEED | CH0 的 10k/50k/100k/400k 及本期范围内自定义速率 | 实测频率误差≤5%，tHIGH/tLOW 合规；同时保存请求值、计算值、寄存器和测量值，不能把 calculated_speed_hz 当实测 | PARTIAL：250 ns 补偿构建在 24C16 / 24C256 台架的 10/50/100/123.456/200/400 kHz 六档频率 PASS；24C256 的 400 kHz 为 392.910 kHz；数字高低段满足对应下限，模拟边沿/其他负载/其他速率点未验证；默认零补偿不继承 PASS，800k/1M 延期 |
| S4-STRETCH | 对端拉伸10ms、超过配置上限、SCL持续低、SDA低但SCL高 | 10ms在允许预算内成功；低段与总deadline分别有界；记录采样误差和失败时实际已执行字节数 | PARTIAL：100/400k 各20次请求10ms拉伸成功；80ms超限、改5ms阈值、SCL/SDA卡低有界退出及表比对通过；实际低段/采样误差待仪器验证 |
| S4-SCAN | 接入已知地址集合，注入NACK/超时，操作取消 | 只发 START+地址+STOP；NACK当缺席，其他错误保留partial并中止；取消在probe边界生效，不声称撤销在途事务 | PARTIAL：0x3C、独立接入的0x60、地址NACK排除、API取消及真实I2cError中止通过；24C16 扫描为0x50–0x57，24C256 为0x50；多个独立器件共存、探测波形及GUI取消未测 |
| S4-RECOVERY | 正常线、SCL卡低、SDA卡低、9脉冲后释放、期间USB断连 | 开漏拉低/释放，无主动推高；实际9 clocks+STOP；reason与实际线状态一致，所有路径释放线并恢复mux，不重放写入 | PARTIAL：受控SCL/SDA卡低分别报错，释放后恢复；第9沿释放时双方软件计数9、两线高、读回正确；脉冲/STOP/开漏、释放延迟及恢复中USB断连仍待测 |
| S2/S4-ISOLATION | 历史双路独立对端与跨端口故障隔离 | 原判据保留供未来扩展使用 | OUT_OF_SCOPE：本期仅 CH0；单通道拉伸/卡低仍分别由 S4-STRETCH/RECOVERY 验收 |
| S6-USB | FS/HS边界长度、在途拔线、坏回复、旧epoch IN回调、重连 | 只有IN完成才rearm；旧回复丢弃；配置/写表/恢复结果未知时不自动重放；重连循环关闭、先读状态 | PARTIAL：FS/HS 各 42 项、写入中复位及 GUI 重连通过；控制提交边界专项仍 BLOCKED |
| S5-ELECTRICAL | 经确认的前端资料和EVT已具备后 | 按PRD完成1.8/2.5/3.3/5V、上拉和VREF精度、保护/ESD/功耗；当前Unsupported不能算通过 | BLOCKED：缺产品前端及电气测量条件 |

EVKMini 增量的接线、无外部上拉/内部上拉启用条件、1089 项去重功能检查及治具 libc 修复已随台架增量记录。该轮只有读取和写后读的已知数据功能证据；11 月 8 日 EEPROM 增量已确认各自六组定点事务的 ACK / repeated START / 末字节 NACK / STOP，不能扩展为完整事务矩阵或故障波形验收。

每项保存板号、接线/上拉、电源、host/ELF SHA-256、SDK/时钟、原始日志和可取得的仪器/波形证据。`tools/hil/run.py` 是只读 smoke runner，其 `hardware_pass=0` 不统计独立 SSD1306/EVKMini 实机入口的结果；没有设备时仍应返回 BLOCKED。本期验收适用性以本表和本期 I2C 范围为准；原台架 18 项表和 WinUSB 增量报告作为历史证据，未测部分不补写 PASS，历史无设备报告保留原样。
