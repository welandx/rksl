# RKSL - Rust Keyboard Screen Selector

一个使用 Rust 编写的 Wayland 屏幕区域选择工具，支持键盘导航和十字线辅助选择。

## 功能特性

- **键盘导航**: 使用方向键精确控制光标位置
- **十字线辅助**: 可视化十字线帮助精确定位
- **区域选择**: 支持矩形区域选择
- **多显示器支持**: 自动检测并支持多个显示器输出
- **Wayland 原生**: 基于 Wayland 协议构建，使用 layer-shell 协议

## 系统要求

- Linux 系统
- Wayland 合成器 (支持 layer-shell 协议)
- Rust 1.70+

### 依赖库

- `wayland-client` - Wayland 客户端库
- `wayland-protocols` - Wayland 协议扩展
- `wayland-protocols-wlr` - wlroots 特定协议
- `cairo-rs` - Cairo 图形库绑定
- `xkbcommon` - 键盘映射处理
- `tempfile` - 临时文件处理
- `memmap2` - 内存映射

## 构建

```bash
git clone <repository-url>
cd rksl
cargo build --release
```

## 使用方法

### 基本使用

```bash
./target/release/rksl
```

启动后，程序将在所有显示器上显示一个透明覆盖层，包含十字线和选择界面。

### 键盘控制

**标准按键**:
- **方向键**: 移动十字线光标
  - `↑` - 向上移动 (键码: 111)
  - `↓` - 向下移动 (键码: 116)
  - `←` - 向左移动 (键码: 113)
  - `→` - 向右移动 (键码: 114)

- **选择操作**:
  - `Enter` - 开始选择 / 完成选择 (键码: 36)
  - `Space` - 开始选择 / 完成选择 (键码: 65)
    - 第一次按下：设置选择区域的起始点
    - 第二次按下：设置选择区域的结束点并输出结果
  
- **退出**:
  - `Esc` - 取消选择并退出程序 (键码: 9)

**备用按键** (如果标准按键不工作):
- `Backspace` (键码: 8) - 退出程序
- `j` (键码: 44) - 开始/完成选择  
- `F1` (键码: 67) - 开始/完成选择
- `F7` (键码: 73) - 开始/完成选择
- `Delete` (键码: 119) - 向上移动

> **注意**: 程序会显示按下的键码用于调试。如果标准按键不工作，请查看控制台输出来确定正确的键码，然后按对应的键。

### 输出格式

选择完成后，程序将输出选择区域的坐标和尺寸：

```
x,y widthxheight
```

例如：
```
100,200 300x150
```

表示选择区域从坐标 (100, 200) 开始，宽度为 300 像素，高度为 150 像素。

### 在脚本中使用

```bash
#!/bin/bash
# 获取用户选择的区域
REGION=$(rksl)
echo "选择的区域: $REGION"

# 解析坐标和尺寸
if [[ $REGION =~ ([0-9]+),([0-9]+)\ ([0-9]+)x([0-9]+) ]]; then
    X=${BASH_REMATCH[1]}
    Y=${BASH_REMATCH[2]}
    WIDTH=${BASH_REMATCH[3]}
    HEIGHT=${BASH_REMATCH[4]}
    
    echo "X: $X, Y: $Y, 宽度: $WIDTH, 高度: $HEIGHT"
    
    # 使用 grim 截图选定区域
    grim -g "${X},${Y} ${WIDTH}x${HEIGHT}" screenshot.png
fi
```

## 界面说明

程序运行时会显示：

- **半透明背景**: 覆盖整个屏幕，便于查看下层内容
- **红色十字线**: 当前光标位置的可视化指示
- **绿色选择区域**: 当开始选择后，显示当前选择的矩形区域
- **黑色边框**: 选择区域的边界线

### 颜色配置

默认颜色配置：
- 背景色: `#FFFFFF40` (白色，25% 透明度)
- 十字线: `#FF0000FF` (红色，不透明)
- 选择区域: `#00FF0040` (绿色，25% 透明度)  
- 边框: `#000000FF` (黑色，不透明)

## 故障排除

### 常见问题

1. **程序无法启动**
   ```
   Failed to connect to Wayland
   ```
   - 确保在 Wayland 会话中运行
   - 检查 `$WAYLAND_DISPLAY` 环境变量是否设置

2. **没有显示覆盖层**
   ```
   No outputs found
   ```
   - 确保 Wayland 合成器支持 layer-shell 协议
   - 检查显示器是否正确连接

3. **键盘输入无响应或按键错误**
   - 程序会在控制台输出按下的键码，如: `Key pressed: 111 (0x6f)`
   - 如果标准按键不工作，查看输出找到正确的键码
   - 常见键码映射问题：
     - 某些键盘布局或系统下键码可能不同
     - 可以使用备用按键 (见上方键盘控制部分)
     - 如果仍有问题，按任意键查看其键码，然后修改源码中的键码映射

### 兼容性

测试过的 Wayland 合成器：
- Sway
- Hyprland  
- wlroots 基础合成器

## 开发

### 项目结构

```
src/
├── main.rs          # 主程序入口和应用逻辑
├── Color            # 颜色处理结构
├── Rect             # 矩形区域结构
├── Buffer           # 绘制缓冲区管理
├── Output           # 显示器输出管理
├── Selection        # 选择状态管理
├── AppState         # 应用程序状态
└── AppWrapper       # Wayland 事件处理包装
```

### 构建选项

```bash
# 开发构建
cargo build

# 发布构建
cargo build --release

# 运行测试
cargo test

# 检查代码
cargo check
```

## 许可证

本项目使用 [许可证名称] 许可证。详细信息请查看 [LICENSE](LICENSE) 文件。

## 贡献

欢迎提交 Issue 和 Pull Request！

## 致谢

- [wayland-rs](https://github.com/Smithay/wayland-rs) - Wayland 绑定
- [cairo-rs](https://github.com/gtk-rs/gtk-rs-core) - Cairo 图形库绑定
- [wlr-protocols](https://gitlab.freedesktop.org/wlroots/wlr-protocols) - wlroots 协议定义