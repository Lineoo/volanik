# volanik #

一些程序化生成的内容。

- `main` - 程序入口
- `window` - winit 窗口管理和输入管理
- `render` - GPU 资源管理
- `skybox` - 天空盒绑定
- `scene` - 场景 uniform 管理
- `control` - 场景参数控制，相机变换
- `overlay` - egui 调试面板
- `remote` - 远程控制：导出渲染图片
- `shaders` 着色器拼接与热重载

# 操作 #

WASD 前后左右 RF 升降 QE 滚转 ZX 时间 F1 显示/隐藏调试面板
F7 退出远程按需渲染模式

# 坐标系 & 常量 #

右手系，+z 为上，+y 为北，弧度优先。

z0 作为地表

# 远程控制 #

程序启动后会在 `http://127.0.0.1:27182` 提供一个 HTTP/JSON 控制接口。
默认只监听本机；需要从其它机器访问时设置环境变量：

```sh
VOLANIK_REMOTE_ADDR=0.0.0.0:27182 cargo run
```

接口没有认证，绑定到 `0.0.0.0` 前请确认所在网络安全。

远程接口需要先确认一次：第一次调用 `GET /health` 会开启远程控制，
并让程序进入按需渲染（节流）模式。之后窗口不再每帧重绘，只在远程请求
到来时绘制；调试面板帧耗时右侧会显示小字“远程控制参与”。
按 F7 退出该模式并恢复连续渲染，下一次远程请求会重新进入。
确认只做一次；F7 只退出按需模式，不需要再次确认。

未确认时调用其它接口会返回 `403 unconfirmed`。

## 接口 ##

### `GET /` 或 `GET /help`

返回接口说明和示例。

### `GET /health`

第一次调用即完成远程控制确认，并进入按需渲染模式；按 F7 退出后再次调用会重新进入。
返回 `confirmed`、`active` 和运行时长。

```sh
curl http://127.0.0.1:27182/health
```

```json
{"ok":true,"confirmed":true,"active":true,"uptime_seconds":12.3}
```

### `POST /export`

把当前渲染帧（包含场景和 egui 面板）写成 PNG。`path` 可以是绝对路径，
也可以是相对进程工作目录的路径；父目录不存在时自动创建。

```sh
curl -X POST http://127.0.0.1:27182/export \
  -d '{"path":"/tmp/volanik.png"}'
```

返回：

```json
{"ok":true,"format":"png","path":"/tmp/volanik.png","width":1601,"height":900}
```

导出不再使用环境变量，也不会在导出后退出程序。
