# USB_BUSTOOL EVT v1.2 KiCad 10 原理图工程

本目录存放 **多功能 USB 总线工具（HPM6360）EVT v1.2 紧凑全功能版** 的完整 KiCad 10 层次原理图工程。

## 目录结构

- `usb_bustool_evt.kicad_pro`：KiCad 10 工程配置（4 层板、嘉立创 `0.127 mm` 默认线宽/间距与过孔规则）。
- `usb_bustool_evt.kicad_sch`：**第 1 页（顶层总图）**，包含 4 张子页框、供电链路摘要与 DNP 裁剪矩阵。
- `01_power_usb.kicad_sch`：**第 2 页**，USB Type-C、`TPD2E2U06DRL`、`0603 500 mA` 保险丝 + `PESD5V0S1BA`、`SY6280AAC` 限流防倒灌开关、`SY8089AAAC` 3.3 V 主降压与星型磁珠分支、`ME6211C18M5G` 1.8 V LDO、`TPS61023DRL` 5.0 V 同步升压、`TPS2553DBV ×2`、四档 `VREF` 开关 `SW1` 及双路 ADC 电压检测分压。
- `02_mcu_core.kicad_sch`：**第 3 页**，`HPM6360IPA`（`U7A/U7B/U7C` 三单元）、`W25Q128JVPIQ`（`XPI0 PA00–PA05`）、`24 MHz` 晶振、片上 DCDC `4.7 µH -> 1.2 V`、`VDD_PMCCAP/VDD_OTPCAP` 独立去耦、`BOOT0/BOOT1`、`PZ01 RESETN`、`PZ02 BOOT_KEY`、JTAG/UART0 测试焊盘与 4 颗状态 LED。
- `03_i2c_digital_fe.kicad_sch`：**第 4 页**，Block A（`PCA9617ADP` + `TMUX1112RSV` 高电平可切上拉 + `PESD5V0S1UL` + `JST-GH 4P`）与 Block B（`TXU0304BQA` + `TXU0204BQA` + `SN74LXC1T45DCK ×8` + `TPD4E05U06DQA ×4` + `2×12 1.27 mm` 防呆牛角座）。
- `04_can_lin.kicad_sch`：**第 5 页**，Block C（`TCAN1044VDRBRQ1` + `ACT45B-510-2P` + 可切 Split 120 Ω + `PESD2CAN` + `3.81 mm 3P` 端子）与 Block C-LIN（`TJA1021xT` DNP 占位）。
- `sym-lib-table` & `lib/usb_bustool.kicad_sym`：项目本地定制芯片库（严格按官方数据手册核对引脚编号与电气类型）。
- `fp-lib-table` & `lib/usb_bustool.pretty/`：项目本地封装库（目前只有 `L_CommonModeChoke_TDK_ACT45B`，按 TDK ACT45B 手册推荐焊盘绘制；手写静态文件，不由脚本生成）。
- `generate_schematic.py` & `build_lib.py`：可重复执行脚本，用于一键重新生成符号库与全部 5 页原理图。
- `exports/`：KiCad 10 CLI 导出的 5 页 PDF（`usb_bustool_evt-schematic.pdf`）、全量 ERC 报告（`erc.json`）与 BOM（`bom.csv`）。

## 用 KiCad 打开与重新生成

1. 直接用 KiCad 10 打开 `sch/usb_bustool_evt.kicad_pro`。
2. 如需通过脚本修改并重新生成全部原理图及导出件：

```sh
~/.local/share/uv/tools/kicad-tools/bin/python sch/generate_schematic.py
/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli sch erc --severity-all --format json --output sch/exports/erc.json sch/usb_bustool_evt.kicad_sch
/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli sch export pdf --output sch/exports/usb_bustool_evt-schematic.pdf sch/usb_bustool_evt.kicad_sch
/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli sch export bom --output sch/exports/bom.csv sch/usb_bustool_evt.kicad_sch
```
