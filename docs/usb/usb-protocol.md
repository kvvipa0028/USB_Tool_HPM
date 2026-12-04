# USB-I2C 协议与 P0 扩展

产品本期范围已调整为 [CH0 单通道、最高 400 kHz](../i2c/i2c-scope.md)。2026-11-08 已移除 CH1 和双端口批次；本页描述当前单通道合同与旧固件兼容规则。

当前固件标识为 `usb_i2c 0.7 (HPM6360)` / `usb_i2c 0.7 (HPM6260)`；PING 版本为 2（host 校验并拒绝 v1），原能力/控制能力结构版本仍为 1。2026-11-07 之前基线及旧批次记录仅作历史参考。本版 CH0 在 100/400 kHz 请求档的回归通过，400 kHz 档的实际 SCL 判据经用户确认。[端口控制](../i2c/control-protocol-v1.md)

## 1. 公共格式与兼容性

设备使用厂商接口，Bulk OUT 为 `0x01`，Bulk IN 为 `0x81`。每个请求有一条对应回复。多字节整数均为 little-endian。

请求头 8 字节：`cmd u8, seq u8, addr u8, reserved u8=0, wlen u16, rlen u16`，随后为 `wlen` 字节负载。`wlen/rlen` 的具体含义见命令表。

回复头 8 字节：`cmd u8, seq u8, status u8, reserved u8=0, hpm_stat u32`，随后为数据。`cmd/seq` 必须匹配当前请求，保留字节必须为零。状态：0 OK、1 NACK、2 I2C Timeout、3 BadRequest、4 I2cError；控制与 multibus 命令另有 5 Busy、6 Unsupported、7 Conflict、8 WrongRole、9 ServiceDeadline；GPIO / UART 命令使用 0–9 及 10（`NotOpen`，未打开串口时写/读/清接收返回 `10`）。旧 `0x10/0x11` 仍只用 0–4；未知状态不得视为成功。

`PING 0x01` 版本已升为 2，不再兼容 v1（当前 host 对 v1 固件报错并提示升级固件）；旧 `I2C 0x10` 始终指 CH0，保留字节不编码端口。CH0 不是 master 时应明确拒绝，不隐式切角色。

| 命令 | 状态 | 请求与回复 |
| --- | --- | --- |
| `0x01 PING` | 已有固件/host | 请求 addr/wlen/rlen 均为 0；成功数据为版本 `2` + ASCII 固件标识（`usb_i2c 0.7 (HPM6360)` / `usb_i2c 0.7 (HPM6260)`），数据最多 64 B |
| `0x02 CAPABILITIES` | 通过 PING v2 同步后查询能力 | 只读，请求 addr/wlen/rlen 均为 0；成功数据见第 2 节 |
| `0x10 I2C` | 已有固件/host | addr 为 7 位地址；wlen/rlen 分别为写/读长度，各 0–256，不能同时为 0；写后读使用 repeated START；成功回复恰好 rlen B |
| `0x11 I2C_PORT` | CH0 6 档请求速率/1–256 B 写入实测通过 | 仅 CH0，显式端口和速率见第 3 节 |
| `0x12` | 已退役，不复用 | 固件返回 BadRequest、hpm_stat=0、无数据；不执行 I2C，见第 4 节 |
| `0x1B–0x1F I2C_INT` | 专用 `PZ06` 中断触发 I2C 自动读取（交叉编译 + 原生/离线回归通过；待接实板） | `0x1B I2C_INT_CAPS`(w0/r24)、`0x1C I2C_INT_CONFIG`(w24+N/r32)、`0x1D I2C_INT_STATUS`(w4/r32)、`0x1E I2C_INT_READ`(w4/r16+max)、`0x1F I2C_INT_CLEAR`(w4/r0)，详见 [int-touch.md](../i2c/int-touch.md) |
| `0x20–0x27` | multibus（SPI / PWM / 捕获），已实现 | 见 [multibus.md](../spi-pwm/multibus.md) |
| `0x30–0x47` | 保留未实现 | 本分支未启用，统一回 `BadRequest` |
| `0x50–0x53 GPIO` | 已接入真实 USB（EVK 8 路 J28 引脚） | `0x50 GPIO_CAPS`(w0/r16)、`0x51 GPIO_STATE`(w0/r24)、`0x52 GPIO_CONFIG`(w20/r24)、`0x53 GPIO_RESET`(w0/r24)；掩码 bit 0..7 依次对应 `PA07/PA24/PC08/PC10/PC11/PC12/PC26/PC27`，支持输入/输出与上拉/下拉；遵循第 5 节 64 B + 1 字节零填充规则 |
| `0x58–0x5E UART` | 已接入真实 USB（EVK `UART1 PC24/PC25`） | `0x58 UART_CAPS`(w0/r24)、`0x59 UART_OPEN`(w12/r16，ch=0，7/8N1~2/Odd/Even，1200–2000000 bit/s)、`0x5A UART_CLOSE`(w4/r0)、`0x5B UART_STATUS`(w4/r28)、`0x5C UART_WRITE`(w4+1..1024/r8，异步 TX、`tx_busy` 重试安全)、`0x5D UART_READ`(w4/r12+max_len，4096 B RX 环形队列非阻塞弹出)、`0x5E UART_CLEAR`(w4/r0)；未打开串口返回状态 `10` (`NotOpen`) |
| `0x60–0x66 BOOT` | USB Bootloader 签名升级与自动回滚 | `0x60 BOOT_INFO`(w0/r64)、`0x61 BOOT_BEGIN`(w256/r0)、`0x62 BOOT_CHUNK`(w4+1..4096/r0)、`0x63 BOOT_FINISH`(w0/r32)、`0x64 BOOT_COMMIT`(w0/r0)、`0x65 BOOT_CONFIRM`(w0/r0)、`0x66 BOOT_REBOOT`(w1/r0)；Ed25519 验签 + Slot A/B/C + 3 次未确认自动回滚，详见 [bootloader-upgrade.md](bootloader-upgrade.md) |

## 2. 能力查询与严格 legacy 降级

`CAPABILITIES` 的成功回复要求 status=0、hpm_stat=0、数据恰好 20 B：

| 数据偏移 | 类型 | 含义 |
| --- | --- | --- |
| 0 | u8 | P0 extension version，当前为 1，与 PING version 独立 |
| 1 | u8 | port_count，当前固件固定为 1 |
| 2 | u8 | flags：bit0 显式端口传输；bit1 旧批次位，当前为 0；bit2 自定义速率；当前值为 5，其余位必须 0 |
| 3 | u8 | reserved=0 |
| 4 | u16 | 每次写、读各自最大长度，1–256 |
| 6 | u16 | 旧 batch 上限字段，当前固定为 0，保留 wire 布局 |
| 8 | u32 | 默认速率 Hz；不支持自定义时即固定速率 |
| 12 | u32 | 最低支持速率 Hz |
| 16 | u32 | 最高支持速率 Hz |

速率范围必须在 10,000–1,000,000 Hz 内，默认值处于区间；不支持自定义时最小、最大、默认三个值相同。不支持显式端口传输时只允许单端口固定速率。为兼容旧双端口固件，Host 仍严格检查其 port_count=1–2、batch 标志及长度的一致性，然后只暴露 CH0；不会发送 CH1/批次请求。上报能力是固件合同，不是硬件验收报告。

**唯一允许降级的回复**：完整 8 B、cmd=0x02、seq 匹配、status=3、reserved=0、hpm_stat=0、无数据。这是当前旧固件对未知命令的精确回复。此时 host 使用 legacy 能力：仅 CH0、100kHz、每方向最多 256 B；不发任何扩展传输。

USB 超时/错误、短包、错序、非零 reserved、带数据的 BadRequest、非零 hpm_stat、未知版本/能力位或自相矛盾的能力都不能降级。它们使会话失效，必须明确重连。能力在连接内缓存，重连重新查询；不从固件标识文字推断能力。

## 3. 显式端口传输

`I2C_PORT 0x11` 请求头的 addr 为 7 位 I2C 地址，reserved=0，wlen=`8 + 写数据长度`，rlen 为实际读长度。负载为：

```
port u8, reserved[3]=0, speed_hz u32, write_data[]
```

端口只允许 0；速率必须满足设备广告范围。写、读各最多 256 B，不能同时为空。完整请求最大 272 B。长度、端口、角色与速率在启动总线动作前校验；非法请求不产生总线副作用。

成功回复 status=0、hpm_stat=0、数据恰好 rlen B。失败回复用公共错误状态，无数据；完整匹配的固件错误不作废 USB 会话，但不自动重放事务。未知状态、错误回复带数据、成功时 hpm_stat 非零或长度不符都是协议错误，作废会话。

这里的 speed_hz 属于该笔事务的明确参数，不代表 host 已完成时序验证。正在进行的事务不得被另一配置请求中途改变。CH1 请求在启动任何总线动作前被拒绝。

## 4. 已移除的功能与兼容性

`0x12` 命令号保留为退役值，不赋予新含义。当前固件对旧批次报文返回完整的 8 B BadRequest、hpm_stat=0、无数据，不启动任何 I2C 传输；CH1 的传输、配置、表、probe、recover 和前端请求同样拒绝。

Host 已删除 `Bridge::batch`、`Device::batch`、批次 codec、`TransferOutcome`，以及 `Capabilities`/CLI JSON 的 `supports_batch`、`batch_max_transfer` 字段。依赖这些接口的调用方需要移除批次调用；CLI `batch` 与非零 `--port` 以参数错误退出 2。GUI 删除批次页签与 CH1 选择器，offline 只创建 CH0 状态。

旧 Host 可按新固件能力使用 CH0；新 Host 可连接旧双端口固件，但有效能力固定为一个通道。旧 PING/I2C-only 固件仍仅支持 CH0/100 kHz。功能裁剪不改变 USB 失败后会话作废、结果未知和不重放规则。

## 5. USB 边界、恢复与验证

一条 USB v2 请求或回复可通过一次 Bulk 传输跨多个 USB 数据包。固件收发缓冲各 4608 B，`wlen` 和 `rlen` 的公共上限都是 4592 B，各命令继续按自己的布局和长度校验（例如 `0x62 BOOT_CHUNK` 单块最大 4096 B 载荷）。

所有请求在 `8 + wlen` 为 USB endpoint MPS 的整数倍时，Host 追加且只追加 1 个零字节形成短包。FS 的 MPS 为 64 B，HS 为 512 B。`wlen` 只计算命令载荷。固件核对完整长度和填充值，缺失、非零或多余的填充都会被拒绝。控制、multibus、GPIO、UART 和 Bootloader 的成功回复在未填充长度为 64 B 整数倍时也追加 1 个零字节。Host 将 IN 接收容量向 endpoint MPS 向上取整。

固件使用一个 OUT 缓冲和一个 IN 缓冲。USB 复位或断开会丢弃待处理请求和旧回复。

收到 `SUSPEND` 后，固件暂停提交 USB 端点传输，丢弃缓冲中待解析的请求。USB 控制器继续持有已提交的 IN 和 OUT 缓冲。`RESUME` 后恢复 Bulk 命令处理。原生回归覆盖挂起、恢复、挂起中复位和端点所有权。

PING 同步完成后才查询能力。同步丢弃阶段使用 4608 B 的 IN 容量接收完整回复。Host 随后以不同 seq 的 PING 对齐，按整条回复排空旧结果。协议或 USB 传输失败会清理并作废会话。I2C 写入可能已经产生部分或完整副作用，重做由调用方在确认目标状态后显式发起。固件 Timeout 与 Host USB Timeout 分别记录。

Host 验证至少覆盖：旧 golden vectors、严格降级的正反例、未知/非法能力、CH0 显式传输布局、长度/速率边界、CH1/退役批次无副作用拒绝、FS 精确 MPS 及最大旧批次回复重连、固件 NACK/Timeout 保留会话、USB 超时/错序作废且请求只发送一次。

USB v2 长报文回归覆盖 FS、HS 的整包边界、4 KiB 边界以及非法填充。固件原生测试从 USB 完成后的缓冲开始，Host 测试覆盖编码、填充、接收容量和解码。High-Speed 实板已通过整包填充边界传输。Full-Speed 多包、填充和恢复仍待实板验证。

2026-11-07 实机已通过旧/新 Host 与固件三组合基本互通、实际 FS（MPS=64）/HS（MPS=512）各 42 项边界、NACK/整笔 Timeout 后继续通信、在途板卡复位导致的会话失效和显式重连。该批实机用例均使用小于 512 B 的应用帧。WinUSB Code 28 已通过 MS OS 1.0 / 2.0 双路径和描述符修订号更新修复；Windows 11 ARM64 VM 自动绑定、CLI/GUI 实板复测通过，见 [Windows 验证](windows-winusb.md)。仍需补全全新 x64 Windows、坏/迟到回复与物理拔线注入、CH0 实际时序；详见台架报告。

## 6. 明确的 offline 后端边界

GUI/CLI 共用 `Device` API；只有显式调用 `Device::offline()` 才进入模型。USB 枚举、打开或同步失败绝不自动转 offline。模型不打开 USB，每次构造时创建 CH0 的全零 256 B EEPROM 表，地址固定为 0x50；其它合法 7 位地址返回 NACK。偏移为第一写字节，后续数据自增写入，读从当前偏移自增，0xFF 后回绕。

模型允许 10kHz–1MHz 速率参数，但只验证范围，不计算线时序。非零端口在模型访问前拒绝；没有批次接口。进程退出/重建后表清零，不提供持久化或设备从机表同步能力。

`DeviceError` 的 session_invalidated 表示会话是否已作废，result_unknown 保守标注已提交 USB 写失败的结果未知。offline NACK 和本地拒绝不会伪造 USB 失联或结果未知；新请求在已失效会话上被本地拒绝，也不代表它又执行了一次。以上模型测试只证明 host 功能与契约，不关闭任何需上板的 P0 验收。
