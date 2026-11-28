# volanik #

一些程序化生成的内容。

- `main` - 程序入口
- `window` - winit 窗口管理和输入管理
- `render` - GPU 资源管理
- `skybox` - 天空盒绑定
- `terrain` - 噪声高度场、球面网格与四叉树 LOD
- `scene` - 场景 uniform 管理
- `control` - 场景参数控制，相机变换
- `overlay` - egui 调试面板
- `remote` - 远程控制：状态编辑与导出渲染图片
- `shaders` 着色器拼接与热重载

# 操作 #

WASD 前后左右 RF 升降 QE 滚转 ZX 时间 F1 显示/隐藏调试面板
调试面板“相机”下有“地表视角 / 球体视角”预设。
F7 退出远程按需渲染模式

# 坐标系 & 常量 #

右手系，+z 为上，+y 为北，弧度优先。

z0 作为地表

# 远程控制 #

程序启动后会在 `http://127.0.0.1:27182` 提供一个 HTTP/JSON 控制接口。

远程接口开始需要先确认一次：调用 `GET /health`，未确认时调用其它接口会返回 `403 unconfirmed`。

`GET /help` 返回接口说明和示例。