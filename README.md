# volanik #

一些有趣的程序化生成内容。

# 架构 #

**0. 项目根**

- `main` - 程序入口
- *Cargo.toml* - 来自 crates.io 的依赖
    - `winit` 窗口管理
    - `wgpu` 渲染
    - `gilrs` 手柄支持
    - `axum` HTTP 接入
    - `egui` 调试窗口
    - `cpal` 音频流

**1. 算法与设备**

- `math` - 数学工具
    - `noise` - 值噪声、Worley 噪声与 fbm
    - `shape` - 形状
- `render` - GPU 资源管理
- `window` - winit 窗口管理
- `input` - 输入状态、命令帧与命令缓冲
- `gamepad` - 手柄轮询、热插拔与映射
- `sound` - 声音系统
    - `dsp` - 声音处理
- `shaders/` WGSL 着色器，以及其拼接与热重载
    - `common.wgsl` 噪声，哈希和常量
    - `atmos.wgsl` 行星与大气
    - `building.wgsl` 混凝土建筑
    - `hud.wgsl` 半透明 HUD 指示器

**2. 引擎**

- `overlay` - egui 调试面板
- `remote` - 远程控制
- `physics` - 行走物理：胶囊体碰撞与地面、墙面接触
- `synth` - 声音合成
- `mesh` - 网格缓冲、顶点布局与渲染管线
- `material` - 程序纹理、mipmap 与采样绑定

**3. 资产**

- `control` - 场景参数控制，相机变换，行走状态与墙跑、墙跳、爬墙
- `skybox` - 天空盒与大气渲染
- `cloud` - 体积云渲染
- `building` - 随机散布的柱子、程序化混凝土纹理与碰撞形状
- `terrain` - 噪声高度场、球面网格与四叉树 LOD
    - `lod` - 四叉树节点选择、视锥裁剪与 LOD 误差
    - `chunk` - 分块网格生成、裙边与高度采样
    - `pool` - GPU 顶点槽位、索引缓冲与分块缓存
- `world` - 世界 uniform
- `cycle` - 昼夜循环，周期、相位与太阳方向
- `time` - 引擎时间，FPS 和 dt
- `music` - 程序化环境音乐：pad 和弦、贝斯、钟琴与混响
- `wind` - 风声
- `hud` - 视角跟随的 HUD 指示器与墙体反馈

*检查确保下层仅依赖该层和上层，如果反向依赖了，说明可能存在问题*

# 操作 #

**键盘**

- WASD 前后左右 RF 升降 QE 滚转 Space 跳跃
- ZX 昼夜 G 控制模式 M 静音
- F1 面板 F2 鼠标锁 F4 重置 F5 重载 F7 退出远程
- 滚轮调节速度 右键缩放

**手柄**

- LT2/RT2 降升 RT 跳跃
- LS 移动 RS 视角和缩放
- B (East) 切换模式 A (South) 跳跃
- DPadLeft/DPadRight 滚转
- DPadUp/Down 调节速度

# 坐标系 & 常量 #

- 右手系，+z 为上，+y 为北，弧度优先。
- z = 0 为地表，圆顶

# 远程控制 #

- 在 `http://127.0.0.1:27182` 提供一个 HTTP/JSON 控制接口。
- `GET /help` 返回接口说明和示例，并进行连接确认，否则其他调用会 403。
- `rg "\"endpoints\":" -A 50 src/remote.rs` 如果需要静态阅读 API 文档的话

# 环境变量 #

- `VOLANIK_REMOTE_ADDR` 远程控制地址，默认本地 27182 端口
