# HPM6360 PWM / Capture / SPI / W25Q128

状态：2026-11-09 已烧录 `usb_i2c 0.5`，PWM / 捕获扩展到 **1 Hz–500 kHz**，支持小数频率设置；PC09 → PC06 回环、计数量化精度和停止机制已验证，**完整绝对精度与独立异步输入仍待参考仪器验收**。2026-11-08 已有 LA2016 输出采集、外部 4 kHz / 65% 输入及 SPI / W25Q128 实板记录。本文件不修改既有 I2C 验收范围。

## 资源与实现边界

| 功能 | 资源 | 接线 |
|---|---|---|
| PWM_OUT0 | GPTMR2 CH1，PC09 | J28[12] |
| CAPTURE0 | GPTMR2 CH0，PC06 | J28[40] |
| SPI SCLK / MOSI / MISO | SPI3，PC20 / PC21 / PC19 | J28[23] / [19] / [21] |
| SPI CS0 | GPIO PC18，active low | J28[24] |
| I2C CH0（保留） | I2C0，PC13 / PC14 | J28[13] / [15] |

PWM 回环：J28[12] → J28[40]，即 PC09 → PC06，是 2026-11-09 的实际接法。信号共地，3.3 V。2026-11-08 使用过 LA2016 CH4 和独立 4 kHz / 65% 信号源；该历史接法不代表本次验证。外接 W25Q128 模块的 /HOLD、/WP 必须处于器件要求的有效状态；软件不更改保护位。板载 XPI 启动 Flash 不在此 API 的访问范围。

- 固件 PING 标识为 `usb_i2c 0.5`，原协议主版本、I2C 命令及 CH0 能力保持不变；仅 multibus 扩展的能力/状态结构升级为 v2。
- PWM 请求范围 **1–500000 Hz**，支持 **0.001 Hz** 请求步长，占空比 **0–1000000 ppm**（0–100%）。GPTMR2 使用独立时钟节点配置为 PLL0CLK0 / 4，即 100 MHz；不重配共享 PLL。输出/捕获分别配置 CH1/CH0，不改 GPTMR3 的 board delay/callback。
- 返回 `clock_hz`、`period`、`high`，用于计算实际采用的配置。它们不是外部实测精度。0%/100% 用 GPIO 恒定电平，停止为低电平；重新配置会先停止输出，不承诺无毛刺在线切换。
- 输出需要 **2000 ms 租约**。Host 会话在短操作之间约每 400 ms 保活；GUI 在输出/捕获运行时约每 250–300 ms 查询状态，全部停止时约每 1 s 查询。USB reset/disconnect 由主循环终止 PWM、捕获和 SPI；显式 GUI 断开先请求 Stop。异常退出依赖固件租约到期，不自动重启输出。
- 捕获为最近可接受的周期/高电平宽度快照，范围 **1–500000 Hz**、输入占空比 **1%–99%**；允许跳过周期。每次最多 8 次捕获 IRQ，完成或耗尽后关闭，主循环至多每毫秒重新启动一轮，避免持续处理 500 kHz 中断。丢弃首个上升沿，读取时检查上升沿时间戳、两次高宽读数和重载标志；低电平时保存高宽，仅与紧邻的下一周期配对，跳过的周期不拼接。重载后丢弃受影响读数。sequence 是发布快照序号，不是输入周期数。
- 捕获超时 **2000–10000 ms**，默认 3000 ms；恒高/恒低或长期无完整新周期返回 `NoSignal`，不沿用旧有效频率。目标为频率误差 ≤1%、占空比误差 ≤1 个百分点；在标称时钟下用计数模型和实板回环核对。500 kHz / 1% 或 99% 的最窄高/低脉冲为 20 ns，电气波形和独立异步输入仍需仪器验证。稳定周期测量不等于动态调制或逐脉冲捕获。
- SPI 支持 **Mode 0–3、8-bit、MSB/LSB、单 CS、1–480 B 全双工**。用户通过 TX 中的 dummy 字节获得额外 RX；一条事务内保持 CS 连续，事务结束释放 CS。
- SPI 请求频率为 **100 kHz–8 MHz**，采用 24 MHz 源和向下量化的硬件分频。例如请求 8 MHz 实际配置为 6 MHz。回复返回 `actual_hz`，不把请求值冒充实际配置。当前 SPI 未接逻辑分析仪；GUI 的“配置 SCLK”是设备分频配置值，不是外部频率测量，SCLK/CS 波形仍未验证。
- SPI 使用独占 HDMA CH0(RX)/CH1(TX)、非缓存区缓冲，不把 USB 接收缓冲直接交给 DMA；100 ms 固件事务超时，失败释放 CS 并停止外设/DMA。现有 I2C 和 USB 不占用这两个 HDMA channel。
- 实板修正：SPI `INTRST` 的完成事件需要先启用对应 `INTREN` 位。驱动在每次事务前启用完成/错误事件，仍由主循环轮询，不启用 SPI3 的 interrupt controller IRQ。否则 DMA 已收到正确 JEDEC 数据，但完成条件一直不满足，最终误报 Timeout。

代码入口：`firmware/usb_i2c/src/multibus.*`（校验、状态、租约）、`firmware/boards/evk/multibus_board.c`（SDK/硬件）、`host/crates/usb-i2c/src/multibus.rs`（wire contract）、`flash.rs`（NOR 作业）、`host/crates/gui/src/multibus.rs`（设备页面）。

## USB 扩展 v1 / v2

沿用 8 B request header：`cmd, seq, 0, 0, wlen:u16LE, rlen:u16LE`。所有多字节数为 little-endian。OUT 在完整帧恰为实际 MPS 倍数时补一个 0；回复延续现有规则，在总长度为 64 B 倍数时补一个 0。旧固件对 capabilities 的精确 BadRequest/Unsupported 回复解释为不支持，其余 malformed reply 会废弃会话。

| 命令 | 值 | Request payload | Response payload |
|---|---|---|---|
| Capabilities | 0x20 | 无，rlen=32 | 32 B 能力 |
| State | 0x21 | 无，rlen=48 | 48 B 状态 |
| PWM | 0x22 | enable:u8、reserved[3]=0、Hz:u32、duty_ppm:u32 | 状态 |
| Capture | 0x23 | enable:u8、reserved[3]=0、timeout_ms:u32 | 状态 |
| SPI | 0x24 | Hz:u32、mode:u8、lsb:u8、len:u16、TX[len] | actual_hz:u32、RX[len] |
| Keepalive | 0x25 | 无，rlen=0 | 无 |
| Stop | 0x26 | 无，rlen=48 | 状态；停止 PWM/捕获，释放 SPI |
| PWM milliHz（v2） | 0x27 | enable:u8、reserved[3]=0、millihz:u32、duty_ppm:u32 | 状态 |

PWM/Capture disable 时，其数值参数必须全 0。返回 status 沿用 0=OK、2=Timeout、3=BadRequest、4=外设错误、5=Busy、6=Unsupported；4 在旧 Host 类型中仍名为 `I2cError`，对本模块表示 SPI/DMA 外设错误，底层原因放在 `hpm_stat`。合法拒绝无数据、无副作用。收到完整设备错误不自动重试；USB 失败/序号错误/异常长度后禁用旧会话，变更类请求保留“可能已执行”。

Capabilities 的 32 B：`[version,pwm_count=1,capture_count=1,spi_count=1]`；offset 4 为 max_spi:u16，6–7 保留 0；从 offset 8 起六个 u32：PWM min/max（Hz）、SPI min/max、lease_ms、capture_max_hz（共六个 u32，结束于 offset 31）。0.4 为 version=1、PWM/捕获上限 100000 Hz；0.5 为 version=2、上限 500000 Hz。

State 的 48 B：前四字节为 version、pwm_enabled、capture_enabled、capture_status（0 Stopped / 1 Waiting / 2 Valid / 3 NoSignal / 4 OutOfRange）；随后十一项 u32：requested_frequency、period、high、clock_hz、capture_period、capture_high、sequence、age_ms、input_high、lease_left_ms、timeout_ms。**offset 4 的 requested_frequency 在 v1 为 Hz，在 v2 为 milliHz**；其余布局不变。无效捕获的 period/high 为 0。停止/租约过期后配置参数可以保留，`pwm_enabled` 才是是否运行的依据。

新 Host 同时解码 v1/v2，并将请求统一表示为 `requested_millihz`；旧固件仅允许整数 Hz。v2 仍接收 0x22 整数 Hz 请求，新增 0x27 接收 1000–500000000 milliHz。旧 Host 会拒绝 v2 能力/状态，必须随固件更新；不能把新状态的 milliHz 当作旧 Hz 解码。基础 USB 协议主版本仍为 1。

## W25Q128 作业

首版为明确器件配置，不是通用 SFDP 探测器。仅接受 **EF4018 / EF7018**，按 W25Q128 的 16 MiB、3-byte address、256 B page、4096 B sector 操作。`EF6018` 不在本次 3 V profile 中。识别失败、受保护或挂起时拒绝继续；不自动更改保护、退出 QPI、恢复挂起或解除 Deep Power Down。

固定 Mode 0 / MSB；默认 1 MHz。支持 JEDEC 识别、读 BIN、区域擦除、BIN 编程、与 BIN 逐字节比对。每次作业创建唯一 `flash-<timestamp>-<pid>-<seq>` 子目录（`<seq>` 为进程内递增序号），保存 `report.json`，读取保存 `read.bin`。编程/擦除还保存：

- `backup-<start>-<end>.bin`：完整、按扇区向外取整的原始区域。
- `intent.json`：器件 ID、用户范围和备份范围。
- `input.bin`：待编程数据快照（编程作业）。

备份写入并 `sync_all` 成功之后才允许擦除；Unix 还同步目录项。磁盘写入或报告持久化失败时停止，不开始下一扇区。Windows 文件数据有 flush，断电后目录恢复行为尚未实测。

编程流程：整受影响区域读取/备份 → 每扇区合并原有数据与用户 BIN → WREN/WEL 检查 → 4 KiB 擦除 → WIP 等待 → 按页编程（全 FF 页可略过）→ 整扇区读回比较。用户范围之外的数据在同一扇区内恢复并一起校验。独立 Erase 要求起始及长度均 4096 B 对齐。未实现 Chip Erase 或自动解除写保护。

取消只在读取 chunk 或扇区之间停止；已擦除的当前扇区会先完成恢复和校验。USB/供电中断无法撤回命令，报告中的 `affected_sectors` 在擦除前持久记录，`result_unknown` 标记未校验的当前扇区；备份不删除，不自动重放。需要恢复时，核对 backup 文件名/intent 中地址，再把备份作为新的 Program 作业输入。

GUI 使用单一 worker，Flash 作业期间不能插入任意 SPI 命令。PWM 在 Flash 状态轮询/传输间保持租约；捕获硬件继续运行，但 GUI 快照在长作业期间不持续刷新，超过 1.5 s 显示为旧快照。单次 I2C 操作若阻塞到 2 s 租约外，PWM 会停止而不会自动恢复。

## 使用

以下是实际设备命令；Program/Erase 会按 4 KiB 扇区改变外接 Flash，请核对范围。

```sh
cd host
cargo build -p usb-i2c -p usb-i2c-gui --locked
./target/debug/usb-i2c --json multibus caps
./target/debug/usb-i2c --json multibus state
./target/debug/usb-i2c --json multibus pwm --hz 1000 --duty 25 --seconds 5 --capture
./target/debug/usb-i2c --json multibus pwm --hz 1.5 --duty 33.3 --seconds 5 --capture
./target/debug/usb-i2c --json multibus capture --seconds 5 --timeout-ms 3000
./target/debug/usb-i2c --json multibus stop
./target/debug/usb-i2c --json multibus spi --hz 1000000 --mode 0 9f ff ff ff
./target/debug/usb-i2c --json multibus flash identify
./target/debug/usb-i2c --json multibus flash read --offset 0x0 --length 4096 --output-dir /tmp/flash-read
# 核对整个向外取整的扇区影响范围后，显式授权擦除：
./target/debug/usb-i2c --json multibus flash program --offset 0x100 --input payload.bin --output-dir /tmp/flash-program --confirm-erasure
./target/debug/usb-i2c --json multibus flash verify --offset 0x100 --input payload.bin
./target/debug/usb-i2c --json multibus flash erase --offset 0x1000 --length 4096 --confirm-erasure
```

GUI 的 PWM/SPI/Flash 均为正式设备页，已移除这三页的本地演示入口。未连接、离线模型、旧固件不支持或 worker 忙时禁用执行。三页与 I2C/EEPROM 共用同一个 USB worker。

- SPI：100 kHz–8 MHz 请求速率、Mode 0–3、MSB/LSB、8-bit/CS0、1–480 B HEX。单次或显式循环执行，循环间隔 50–60000 ms；出错/断连/其他 USB 操作立即解除循环，不积压和自动重放。记录保留提交时 TX、配置、设备序列号、配置 SCLK、真实 RX 和 Host 耗时，最近 200 条可导出 CSV。Host 耗时不是总线线速测量。
- PWM/捕获：配置草稿只在“应用并启动输出”后下发；输出/捕获独立启停。显示设备计数配置与独立输入实测值，Waiting/NoSignal/OutOfRange/Stopped/快照过期均不沿用旧读数；最近 240 个状态样本形成历史曲线并可导出 CSV，不宣称逐周期无丢样采集。
- Flash：先识别器件，选择 1 B–16 MiB BIN，支持文件/读回分页 HEX 预览；Read/Verify 直接执行，Program/Erase 先锁定范围、字节和输出目录快照，再二次确认。确认前配置暂时锁定，需放弃快照才能修改；后台执行提供进度和取消（按钮或 Esc），结果含配置速率、完成字节、备份及报告路径，可另存 BIN/JSON。

默认 Flash 输出在用户目录 `Documents/USB-I2C/Flash`，也可选择其他目录；每次作业创建独立子目录，备份/报告不会相互覆盖。关窗先请求取消 Flash 作业并等待当前扇区收尾；正常 worker 退出尝试 Stop，强制退出依赖租约。

## 2026-11-08 实板结果与剩余验收

- 烧录、OpenOCD verify、capabilities、JEDEC `EF4018` 通过。首个 SPI timeout 已定位并修复，修正版重新烧录校验。
- PWM `1 kHz / 25%` 的 LA2016 测量约 `999.6–999.8 Hz / 25.010–25.015%`（5 MHz 采样，两个界面测量点；不是整个采集的统计范围）。原始 `pwm-1khz-25pct.kvdat` 已保存。捕获端连续 10 s 获得 39 个有效查询快照，约 `4000.96–4001.12 Hz / 64.9996–65.0022%`；初始一个快照处于 Waiting。
- SPI Mode 0/3、MSB/LSB、6 档请求频率、17 种读事务长度共 408 个组合读回一致，另验证 1 B WDIS、2 B status、4 B JEDEC。8 MHz 请求实际分频为 6 MHz；这是配置值，未用仪器测量 SPI 时钟。USB 为 High Speed。
- 用户授权不备份原始数据；先直接擦除最后两个扇区 `0xFFE000..0xFFFFFF`，再写入测试图案。32 页编程、4099 B 跨页/跨扇区 Program、扇区内保留字节恢复、Read/Verify、扇区边界 Cancel、Erase 均通过。标准 Flash 作业仍按现有实现备份**测试生成的数据**。最终测试区全 FF，紧邻前方的 64 B 哨兵区域不变；不声称检测了全部其他地址。
- Flash 作业期间 PWM 保活、外部捕获新鲜度、I2C CH0 100/400 kHz 的 32 B EEPROM 读回通过。无保活时 1500 ms 查询仍输出、2150 ms 查询已关闭；Keepalive/重新连接不重启输出。USB bus reset 后 PWM/捕获停止，SPI 再次读取 JEDEC 成功；这些是状态/通信证据，未测停止电平的外部延迟。

复现入口（最后一个命令会永久丢弃末尾 8 KiB 原始内容）：

```sh
cd host
cargo build -p usb-i2c --example multibus_hil --locked
./target/debug/examples/multibus_hil --mode lease --report /tmp/multibus-lease/report.json
./target/debug/examples/multibus_hil --mode usb-reset --report /tmp/multibus-reset/report.json
./target/debug/examples/multibus_hil --mode flash --report /tmp/multibus-flash/report.json --erase-last-two-sectors-without-backup
```

## 2026-11-09 PWM / 捕获扩展结果

749 个回环组合通过，覆盖 1 Hz 下限、500 kHz 上限、小数及非整除频点、500 kHz / 1%–99% 扫描、0%/100% 无周期输入。最大请求到捕获偏差为频率约 0.249%、占空比约 0.249 个百分点。50 s / 500 kHz / 1% 连续读取得到 6930 个有效状态、0 个无效状态，并进行 50 次 I2C/SPI 只读共存操作；该测试跨越约 42.95 s 的 GPTMR 重载。租约到期、旧整数 Hz 命令及 USB reset 停止回归通过。

剩余验收：扩展后 PWM/捕获的绝对精度、独立异步输入、20 ns 电气脉冲及动态频率变化；SPI Mode 1/2、CS/时钟波形、Full Speed USB；实际拔线/掉电中断和恢复、Flash 写保护/挂起的实物注入、16 MiB 全地址测试及 Windows GUI 实机操作回归。已通过的 Host 模型和同源回环不能替代这些项目。

依据：本机 HPM SDK v1.13.0；[HPM6300 用户手册 Rev2.8 §46](https://www.hpmicro.com/Public/Uploads/uploadfile/files/20241231/HPM6300UMV28.pdf)、[SDK GPTMR](https://hpm-sdk.readthedocs.io/en/v1.13.0/samples/drivers/gptmr/index_en.html)、[W25Q128JV Rev I](https://www.winbond.com/resource-files/W25Q128JV%20RevI%2008232021%20Plus.pdf)。
