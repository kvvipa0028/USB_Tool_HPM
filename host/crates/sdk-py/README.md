# usb-bustool（Python SDK）

纯 Python（仅依赖标准库 `ctypes`）封装，通过 `host/crates/sdk-c` 产出的 `usb_bustool` 共享库访问 HPM6360/HPM6260 USB 总线工具的功能（I2C / SPI3 / PWM / 捕获 / GPIO / UART1）以及显式 `Device.offline()` 模型。

## 动态库查找顺序

1. 环境变量 `USB_BUSTOOL_LIB` 指定的完整路径；
2. 包目录内的 `libusb_bustool.dylib` / `usb_bustool.dll` / `libusb_bustool.so`；
3. 仓库 `host/target/release/` 或 `host/target/debug/` 下的编译产物。

## 快速运行

```sh
# 先构建共享库
cd host && cargo build -p usb-bustool-c --release --locked && cd ..

# 运行离线单测
PYTHONPATH=host/crates/sdk-py pytest -v host/crates/sdk-py/tests/test_sdk.py

# 连接 HPM6300EVK 时执行实板回环与只读外设校验
PYTHONPATH=host/crates/sdk-py USB_BUSTOOL_RUN_HW=1 pytest -v host/crates/sdk-py/tests/test_sdk.py
```
