# S0–S2 PC 测试与实机验收矩阵

本文覆盖 `usb-i2c` 共用库、CLI、PC GUI 的离线模型与 HIL 入口。2026-11-07 已完成 EVK + SSD1306 的主机通信、USB 边界、兼容及会话实测，当前结果见下表。离线运行仍不打开 USB，不能证明 FIFO、ACK、时钟精度、真实双路并发或 Windows 驱动；本轮功能通过项与完整验收缺口分别记录。

2026-11-07 范围调整：本期仅 CH0、最高 400 kHz；大于 400 kHz 延期，CH1/双路并发不适用。依据和当前剩余项见 [本期 I2C 范围](i2c-scope.md)。2026-11-08 已进一步移除 CH1 和批次实现；下文 CLI/offline 合同描述当前单通道行为，历史硬件记录单独保留。

## CLI 合同

原有 `list`、`ping`、`write <addr> <hex...>`、`read <addr> <len>`、`wr <addr> <len> <hex...>` 语法保留。地址支持十进制或 `0x` 前缀；数据字节始终按十六进制解析。

新增全局选项可放在子命令前后：

- `--offline`：使用本进程内全新的 CH0 EEPROM 模型，256 B、地址 `0x50`、初值全零。进程结束后数据丢失；不会因真实 USB 失败自动切入此模式。
- `--port 0`：仅 CH0；所有非零值在打开设备前拒绝。
- `--speed-hz <Hz>`：请求速率。离线模型检查 10kHz–1MHz 范围，不模拟时序；真实设备按实际能力接受或拒绝，不悄悄降速。
- `--json`：stdout 只输出一个 JSON 结果；错误同样有结构化结果和非零退出码。`--help` 保持 clap 的普通文本行为。

`info` 返回固件信息和 CH0 有效能力。`batch`、`--ch0-*`、`--ch1-*` 已移除；旧批次调用按参数错误退出 2。所有单笔操作仍无自动重试。

```sh
cd host
cargo build -p usb-i2c --locked --offline
./target/debug/usb-i2c --offline --json info
./target/debug/usb-i2c --offline --port 0 --speed-hz 400000 wr 0x50 16 80
./target/debug/usb-i2c --offline --json read 0x50 4
```

JSON envelope v1：

```json
{
  "schema": "usb-i2c.cli",
  "schema_version": 1,
  "backend": "offline",
  "command": "read",
  "ok": true,
  "data": {"port": 0, "address": 80, "speed_hz": 100000, "written": 0, "data": [0]},
  "error": null
}
```

失败时 `error` 包含稳定的 `code`、可读 `message`、`session_invalidated` 和 `result_unknown`。错误码为 `invalid_argument`、`unavailable`、`operation_failed`；不通过错误文本猜测设备能力。参数解析失败的 `command` 为 `invalid`。成功退出 0，命令行参数错误退出 2，操作失败退出 1。USB/协议失败保留会话失效和结果未知语义，不重放原操作。

`info.data.capabilities` 给出 `extension_version`、`port_count`、`max_transfer`、`fixed_speed_hz`（当前/默认）、`min_speed_hz`、`max_speed_hz`、`supports_custom_speed`、`supports_port_transfer`。这些值属于当前选择的 backend；port_count 固定为 1，旧双端口固件也只暴露 CH0。离线能力不是已连接设备能力。

## 无设备检查

在仓库根目录执行：

```sh
cargo test --manifest-path host/Cargo.toml -p usb-i2c --all-targets --locked --offline
python3 -m unittest discover -s tools/hil -p 'test_*.py'
python3 tools/hil/run.py --mode offline --report outputs/hil/offline.json
```

HIL runner 支持 Python 3.9+，仅使用标准库，通过 CLI JSON 执行用例，不依赖尚未交付的 Python SDK。每次 CLI 只有一次尝试；进程超时标为结果未知，不重试。可用 `--cli <绝对路径>` 选择构建产物，`--timeout <秒>` 设置单进程期限。

模型用例的 oracle：

| 用例组 | 预期 | 证明范围 |
| --- | --- | --- |
| TC-CLI-01/02、TC-CAP-01 | 显式 offline 身份、CH0 模型能力、稳定 JSON | CLI/能力合同 |
| TC-MODEL-READ-CH0 | 新模型 CH0 读回全零 | 初值和端口访问 |
| TC-MODEL-WRAP-CH0 | 同一事务从偏移 0 写 1..255 后读 4 B，得到 `[0,1,2,3]` | EEPROM 自增、写入、回绕；每次 CLI 重置模型不会导致跨进程假读回 |
| TC-MODEL-SPEED-* | 六个目标速率接受并回报请求值；越界拒绝 | 参数范围，不是实际频率 |
| TC-MODEL-PORT-REJECT-1/2/255 | 非零端口在设备打开前被拒绝，退出 2 | 已移除端口不可访问 |
| TC-CLI-BATCH-REMOVED | `batch` 不再被命令行解析器接受，退出 2 | 已移除的功能入口 |
| TC-MODEL-*-REJECT | 长度超限、空传输被拒绝 | 参数边界 |
| TC-CLI-ARGUMENT-ERROR | 非法参数生成结构化错误并非零退出 | 自动化错误合同 |

库测试继续覆盖 v1 golden vectors、能力支持/不支持/损坏、会话失败、不自动重放、CH1 拒绝及离线状态行为；固件 native 测试验证退役批次不启动传输。GUI 测试覆盖用户动作到同一 backend 的映射和已删除入口不可见。CLI runner 无法证明同一连接内的全部生命周期，不能替代库的 Transport 模型测试。

报告 `usb-i2c.hil` v1 保存 CLI SHA-256、仓库提交、主机环境、UTC 时间、命令、退出码、原始 stdout/stderr、解析结果和耗时。`MODEL_PASS` 只累计 `model_pass`，`hardware_pass` 始终为 0，另列 `pending_hardware`。报告不得用于关闭 S1/S2 的硬件验收。

## 真实 USB 模式的当前边界

```sh
python3 tools/hil/run.py --mode usb --report outputs/hil/usb-smoke.json
```

`tools/hil/run.py` 的 USB 模式只做枚举、PING/能力及受支持状态查询，不向目标发送 I2C 事务。必须恰好枚举到一台桥；没有设备或多台桥时报告 `BLOCKED`、退出 2，不自动选择模型或某一台设备。正常得到 `USB_SMOKE_PASS` 仅表示协议冒烟通过，`hardware_pass` 仍为 0；该字段不汇总下面独立实机入口的结果。

2026-11-07 新增并实测的 `tools/hil/ssd1306.py` 与 Rust `ssd1306_session` 示例会向真实板卡发送事务，覆盖速率/长度、控制、会话、USB 边界及连续写入。接线、执行条件、恢复流程和命令见 [SSD1306 台架回归](ssd1306.md#ssd1306-台架回归)。SSD1306 不提供本轮可用的独立显存读回判据，写入成功不等同于逐字节数据完整性验证。

同日新增 `tools/hil/evkmini.py`：通过真实 CLI 与 CDC 参考从机完成 CH0 已知数据读回、写后读、当前地址连续读、回绕及受控故障验证。六档请求速率的数据矩阵和 100/400 kHz 故障子集取得 1089 项去重功能 PASS；原始失败及修复过程保留。台架无外部上拉，DUT 内部上拉启用；没有逻辑分析仪，不能关闭实际频率或协议/恢复波形验收。执行方法见[控制对端入口](siggen-control-peer.md#ch0-主机实板回归入口)。

2026-11-08 新增 `tools/hil/eeprom24c16.py`：在用户授权覆盖内容后，针对真实 24C16 执行 100/400 kHz 请求值下的整片、分页、分区和容量边界验证。128 轮随机读写与共 342,216 B 比对零失配；25 个流程分组通过。输出中的 `DATA_FUNCTION_PASS` 只表示该台架的数据功能通过，不覆盖频率、波形、电气或 GUI EEPROM 页面。脚本默认拒绝写入，必须显式传入 `--destructive`，不会备份原内容；见 [执行说明](eeprom24c16.md)。

2026-11-08 随后补充 LA2016 原始波形验证：定点写入/读回协议 PASS；100 kHz 请求实测 97.325 kHz（−2.675%，PASS），400 kHz 请求实测 360.262 kHz（−9.934%，频率精度 FAIL）。每档统计 330 个 SCL 周期；数字门限宽度不替代模拟边沿测量。整片重复回归仍为数据功能 PASS。

随后进行 20 MHz / 50 ns 频率复测：每档重新采集并统计 330 个周期，100 kHz 档为 97.326 kHz（−2.674%，PASS），400 kHz 档仍为 360.262 kHz（−9.934%，FAIL）；上升沿、下降沿及独立页写窗口结果一致，74 字节定点协议继续通过。

同日继续完成频率修复及六档复测。当前 3.3V／模块 10 kΩ 上拉台架显式启用 250 ns 补偿后，六档实测均满足 ±5%；400 kHz 实测 392.927 kHz（−1.768%），222 字节定点协议正确。补偿固件的 6/6 native 测试、静态分析、目标编译/烧录校验通过；24C16 整片回归 25 组、128 轮随机读写、342,216 B 比对零失配。新建构建默认零补偿，更换接线或负载须重新标定；旧失败记录保留。

## S1/S2 实机验收矩阵（2026-11-07 基线，11-08 增量）

| ID | 设置与操作 | 通过条件 | 必须保存的证据 | 当前状态与覆盖 |
| --- | --- | --- | --- | --- |
| TC-MST-READBACK | 当前 USB 桥 CH0 + EVKMini 0x60，10–400k 六档；独立读/写后读/当前地址读、1–256 B、回绕 | 返回数据与独立 CDC 表及 Host 模型一致 | CLI/CDC 原始日志、表比对、固件 hash、接线 | PASS（数据功能）：100/400k 另各200轮随机比对；repeated START 波形仍未测 |
| TC-S1-SLV-100K/400K | CH0；release 构建的 slave_proto + slave_test；随机读、当前地址读、重复 START、0xFF 回绕 | 每档原200轮冒烟及建议10min连续比对，错误数0 | 板号/ELF hash/SDK/时钟、接线/上拉、9-word结果、表比对、原始日志、最大ISR延迟 | NOT_RUN：本轮 EVKMini 用于主机验收的参考从机；历史 T1.9 100k 通过、400k 待重测状态保留 |
| TC-S1-SLV-1M | 高速预留 | 不作为本期出口 | 历史记录保留 | DEFERRED：用户已将本期验收上限定为 400 kHz |
| TC-S1-TIMING | CH0；10k/50k/100k/400k 及范围内自定义点，测量 SCL | 本期各档频率误差≤5%，高低电平时序符合设计 | 计算输入/寄存器、实测频率、波形及仪器设置 | PARTIAL：250 ns 补偿构建在 24C16 / 24C256 台架的 10/50/100/123.456/200/400 kHz 六档频率 PASS；400 kHz 分别为 392.927 / 392.910 kHz；数字高低段满足对应下限，但模拟边沿、其他负载和任意速率点未验证；默认零补偿不继承此结论；800k/1M 延期 |
| TC-S2-COMPAT | 旧host/新固件、新host/旧固件、新host/新固件 | v1兼容；旧设备CH1/非100k等不支持操作明确拒绝；超时/损坏不得当legacy | 精确版本、原始请求/回复、结果 | PARTIAL：三组合基本通信及旧设备限制通过；新host/新固件已完成外部已知数据比对；旧组合读回、坏回复/传输超时降级注入未测 |
| TC-S2-MM-OVERLAP | 两独立对端、双路长事务批次 | 波形可见CH0/CH1活动重叠，两个结果和数据独立正确 | 双路同步采集波形、对端数据、批次结果 | REMOVED：CH1/双端口批次实现已删除；本行只保留旧验收 ID |
| TC-S2-FAULT-ISOLATION | 一端NACK或SCL卡低至timeout，另一端正常 | 正常端按自身deadline完成；错误不串端 | 两路波形、起止时间及逐端口结果 | REMOVED：跨端口实现已删除；历史 CH0 成功/CH1 NACK 证据保留，CH0 自身卡线/拉伸仍在 S4 验收 |
| TC-S2-USB-FAILURE | USB FS/HS整包边界、跨包/截断、迟到回复、拔线及重连 | 会话失效；未确认写入未知；无自动重放；重连不恢复循环 | USB/worker日志、对端实际执行计数、断线时序 | PARTIAL：真实 FS/HS 各 42 项、在途复位会话失效/未知结果和 GUI 停循环通过；拔线/损坏/迟到回复未测 |
| TC-S2-WINDOWS | 全新Win10/11 x64，app模式插入、PING和基本I2C | WinUSB免驱、准确身份/能力、基本读写正确 | OS版本、驱动信息、host/固件版本、运行日志 | PARTIAL：Windows 11 ARM64 VM 自动绑定、27 项 CLI 与 GUI 实板复测通过；全新 Win10/11 x64 实体机及 xHCI 待测，见 [补充记录](../usb/windows-winusb.md) |

本期不要求 CH1 接线或 M/M 双独立对端。CH1/批次已从实现中移除；旧记录不作为当前能力。CH0 的真实 SCL 卡低、FIFO 服务和电气状态仍须通过实板验证。

## EEPROM GUI 真实作业增量（2026-11-08）

EEPROM 页已移除本地镜像，改为真实 USB worker 作业。新增独立 EEPROM 页回卷模型、8 种预设地址映射、跨页/分区与邻区保护、USB 长度上限、写保护/超时/短读/传输故障、取消、离线拒绝、实际按钮点击及 App 忙状态隔离测试；库 86 项、GUI 182 项通过（包含 32 KiB 输入后操作按钮仍可点击）。Windows all-targets 编译、Clippy 与 macOS release 构建通过。

新 GUI 后台的实板测试为默认跳过的 opt-in 测试，本轮已显式执行通过：11 组生产 worker 作业，含 100/400 kHz 整片和跨页/分区写、邻区保护、按页停止及成功后恢复初始内容。共实读 17,602 B、写入校验 7,362 B，零差异；停止作业确认完成 16 B 后结束。macOS 原生窗口 BIN 导入、实际写入并校验、整片读取及 BIN / JSON 导出通过；最终数据与测试前 2 KiB 镜像逐字节一致。执行入口、参数与边界见 [EEPROM 工具](eeprom-gui.md)。

## 24C256 实板验证增量（2026-11-08）

新增 `eeprom::tests::c256_hil::real_usb_worker_24c256_matrix_and_restore`，强制显式写入 opt-in、独立 32 KiB 备份和新输出目录；失败即停，不自动重试写入。生产 worker 实板完成 246 组作业、128 轮随机写入，1,034,543 B 实读比对零差异；两档取消各验证开始前零写入、完整 64 B 页校验后停止及整片邻区不变。地址覆盖 `0x003F/0040`、`0x00FF/0100`、高地址位和 `0x7FFF`；两档分别执行固定等待与 ACK 轮询。CLI 另测物理页回绕和容量顺序读回绕。

macOS 原生 GUI 完成 32 KiB 导入与预览、真实写入后点击停止、部分 BIN 与 JSON 导出、未写尾部核对、400 kHz 请求下整片恢复和最终读取导出。最终镜像经独立 CLI 在 100/400 kHz 再读，均与测试前备份一致。新器件的 LA2016 六档波形为 20 MHz 原始采样，234 字节协议正确；六档实测频率偏差均在 ±5% 内，400 kHz 为 392.910 kHz（−1.773%）。

该台架轮次的新增测试编译、28 项 EEPROM targeted regression、GUI all-targets Clippy 通过；当时生产程序与固件未改动，未重复未受影响的全量回归/固件构建。随后修复 SSD1306 Host 示例 Clippy 并执行提交前软件回归。真实 WP、掉电保持、USB 物理拔线、Windows 原生运行、模拟边沿和全矩阵故障波形仍未验证。
