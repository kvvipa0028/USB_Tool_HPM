# Windows WinUSB 自动绑定与实机验证

2026-11-07 已修复 HPM6360EVK 在 Windows 11 ARM64／Parallels 中的 WinUSB Code 28，并通过当前环境的实板 CLI、GUI 复测。系统自动选择 Microsoft `winusb.inf`，`Service=WINUSB`、`ProblemCode=0`；没有手动安装 INF 或修改注册表。全新 Win10/11 x64 实体机及 xHCI 自动绑定仍待验收。

完整证据、固件 SHA-256 和限制已在同次复测记录中确认；此前 2026-11-07 早期基线中的 Code 28 属于修复前问题。

## 故障依据

修复前固件只有 BOS + MS OS 2.0 路径。macOS 能从实板读取完整的 `WINUSB` Compatible ID 和 `DeviceInterfaceGUIDs`，但 Windows 虚拟 EHCI／`ROOT_HUB20` 路径没有产生 `USB\MS_COMP_WINUSB`，PnP 返回 Code 28。Windows 的 `usbflags\120900010100` 留有 `osvc=00 00`，而固件对 MS OS 1.0 的字符串索引 `0xEE` 返回 STALL。

同一修复版固件在 macOS 实板查询中报告 `bcdUSB=0x0210`、BOS 长度 33；Windows WinUSB 查询则看到 `bcdUSB=0x0200`，BOS 请求返回错误 31。这说明当前 guest 路径的描述符视图与物理设备不同。MS OS 1.0 兼容路径使这条路径成功发现 `WINUSB`；具体由哪一层改写或过滤描述符，尚未通过 USB trace 定位。

Windows 用 VID、PID 和设备修订号组成设备特定注册表键，并缓存 OS 描述符支持情况。将 `bcdDevice` 从 `0x0100` 更新为 `0x0101` 后，新键记录为 `osvc=01 17`，旧键保持不变。[Microsoft 注册表说明](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/usb-device-specific-registry-settings)

## 固件实现

- `firmware/usb_i2c/src/usb_desc.c` 同时提供 MS OS 1.0 的字符串、Compatible ID、REG_MULTI_SZ 接口 GUID，以及原有 MS OS 2.0 描述符；两条路径使用相同接口 GUID。
- `usb_i2c_msos_request()` 对 vendor code `0x17`、方向、recipient、`wIndex` 和单接口 `wValue=0` 做边界检查，非法请求返回 STALL；USB core 按主机 `wLength` 截短响应。
- `firmware/usb_i2c/cmake/cherryusb_msos.cmake` 在构建目录生成 CherryUSB core 副本，插入上述处理入口。HPM SDK 1.13.0 原处理分支用 `if/else-if`，同时注册 v1/v2 会遮蔽 v2；v1 属性路径还直接用 `wValue` 索引数组。构建适配避免这两处问题，不改仓库外 SDK。入口匹配失败或源文件不在目标中时构建失败；升级 SDK 仍须人工复核分发逻辑。
- 补齐接口引用的字符串索引 4，并使 device qualifier 的 USB 版本与 device descriptor 一致。

VID/PID、serial、bulk endpoint、应用协议和固件版本字符串 `usb_i2c 0.2` 保持原合同；本次 USB 描述符修订号为 `0x0101`，精确二进制由 SHA-256 标识。Windows 自动绑定依靠 Compatible ID，接口 GUID 用于应用发现设备。[Microsoft WinUSB 自动安装说明](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/automatic-installation-of-winusb)

## 构建与针对性测试

```sh
source tools/env.sh
cmake -S firmware/tests -B /tmp/i2c-native \
  -DCHERRYUSB_ROOT="$HPM_SDK_BASE/middleware/cherryusb"
cmake --build /tmp/i2c-native
ctest --test-dir /tmp/i2c-native --output-on-failure

cmake -S firmware/usb_i2c -B firmware/usb_i2c/build -GNinja \
  -DBOARD=hpm6300evk -DHPM_BUILD_TYPE=flash_xip \
  -DCMAKE_BUILD_TYPE=release
ninja -C firmware/usb_i2c/build
```

本机曾因继承的 `CPATH=/usr/local/include` 等 Host 环境变量污染 RISC-V 构建而失败；仅在交叉构建子进程清除 `CPATH`、`C_INCLUDE_PATH`、`CPLUS_INCLUDE_PATH`、`LIBRARY_PATH`、`SDKROOT` 后构建通过。没有修改全局 shell 配置。无 SDK 时原生测试只构建原有四项，不能据此声称描述符测试通过；本次实际运行五项，均通过 ASan/UBSan 和严格编译告警检查。

## 当前实测范围

SSD1306 仅作为 I2C 验证对端。GUI 通过通用 I2C 页面扫描地址、发送手动填写的原始字节并恢复总线，没有 SSD1306 专用驱动或显示功能；默认文字由独立 Host 示例写入。

| 项目 | 结果与边界 |
| --- | --- |
| Windows 自动绑定 | PASS：Windows 11 10.0.26200 ARM64、Parallels 虚拟 EHCI；Microsoft `winusb.inf`，Code 0 |
| Windows CLI | 27/27 PASS：list/info/scan，100/400 kHz 各 10 种写入长度，缺席地址 NACK、后续成功写入、recover、port-state |
| Windows GUI | 连接、完整扫描 `0x3C`、写入和恢复通过；循环写入中 JTAG 复位后停止并提示结果未知；显式重连不自动重放，重新保存配置后手动写入成功 |
| 描述符 | macOS 实板读取 BOS、MS OS 1.0/2.0、字符串及非法请求后的恢复通过；Windows MS OS 1.0 device recipient 和 MS OS 2.0 vendor 请求通过 |
| Mac 回归与恢复 | 最终 info/scan 成功，两端口为默认 idle master，18 笔默认文字写入成功；GUI 已关闭，VM 已停止，USB 回到 macOS |

Windows `WinUsb_ControlTransfer` 会为 interface recipient 改写 `wIndex` 的低字节，因此该 API 不能直接验证 MS OS 1.0 `0xC1/wIndex=5` 原始请求。本次通过 macOS 原始控制传输验证；Windows 的 device-recipient 属性请求成功。[Microsoft API 约束](https://learn.microsoft.com/en-us/windows/win32/api/winusb/nf-winusb-winusb_controltransfer)

Windows GUI 的角色/表/CAS、扫描取消与物理拔线尚未覆盖；本次使用 x64 程序运行于 ARM64 模拟环境，不能替代全新 Win10/11 x64 实体机验收。写入成功是桥返回的结果，不是独立显存读回或波形证据。WinUSB 修复后的旧 18 项基线为 **11 PARTIAL、7 BLOCKED、0 FAIL**。后续用户将本期调整为 CH0 单通道、最高 400 kHz，当前适用性见 [范围说明](../i2c/i2c-scope.md)；旧总数不作为本期统计，完整验收仍为 PARTIAL。

## 实机复现检查

刷入修复固件并重新枚举后，在目标 Windows 上检查设备及驱动，再运行当前 CLI：

```powershell
$device = Get-PnpDevice -PresentOnly -InstanceId 'USB\VID_1209&PID_0001*'
$device | Select-Object Status, Class, FriendlyName, InstanceId
Get-PnpDeviceProperty -InstanceId $device.InstanceId -KeyName `
  DEVPKEY_Device_Service, DEVPKEY_Device_ProblemCode, `
  DEVPKEY_Device_DriverInfPath, DEVPKEY_Device_CompatibleIds

.\usb-i2c.exe --json info
.\usb-i2c.exe --json scan
.\usb-i2c.exe --json write 0x3c 00 e3
```

这条写入是 SSD1306 的 control byte + NOP，仅适用于本台架。先记录驱动状态和日志，不以手动安装驱动替代自动绑定验收。GUI 测试前关闭占用设备的 CLI 会话；重连后读取实际状态、重新保存配置，再显式发起新操作。
