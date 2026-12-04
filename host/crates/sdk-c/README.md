# usb-bustool-c（C99 SDK）

面向桌面端 C / C++ / LabVIEW / 产线测试程序的 HPM6360 USB 总线工具动态库封装（Rust `cdylib` + C99 头文件 [`include/usb_bustool.h`](include/usb_bustool.h)）。

## 特性与安全边界

- **单句柄线程安全**：内部通过 `Mutex<Device>` 串行化单设备 USB 会话；同一时刻 CLI / GUI / C SDK 不能争抢同一台设备的 Bulk 接口。
- **不吞异常、不盲目重试**：所有接口均保留 `session_invalidated`、`result_unknown`、协议 `status` 与 `hpm_stat`，调用方可通过 `ubt_last_error()` 读取完整上下文；失败的写操作绝不自动重放。
- **支持总线**：I2C（主机传输 / 端口角色 / 从机寄存器表 CAS / 扫描 / 恢复）、SPI3、PWM / 频率捕获、GPIO（8 路 J28）、UART1（`PC24/PC25`）；显式区分真实 USB 与 `ubt_open_offline()` 模型。

## 构建与运行（macOS 示例）

```sh
cd host
cargo build -p usb-bustool-c --release --locked

# 编译 C99 测试与示例（严格告警）
cc -std=c99 -Wall -Wextra -Werror \
  -I crates/sdk-c/include crates/sdk-c/tests/c_api_test.c \
  -L target/release -lusb_bustool -Wl,-rpath,"$PWD/target/release" \
  -lpthread -o ../build/c_api_test

../build/c_api_test          # 离线模型 + 多线程 + 结构体布局测试
../build/c_api_test --usb    # 连接 HPM6300EVK 时执行实板回环与只读外设校验
```
