# volanik #

一些程序化生成的内容。

- `main` - 程序入口
- `window` - winit 窗口管理和输入管理
- `render` - GPU 资源管理
- `skybox` - 天空盒绑定
- `scene` - 场景 uniform 管理
- `control` - 场景参数控制，相机变换
- `overlay` - egui 调试面板
- `remote` - 远程控制：读取/操作 egui 组件树，导出渲染图片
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

每帧 egui 会生成 accesskit 组件树，`remote` 模块把它整理成 JSON。
`id` 是 egui 组件 id，以十进制字符串返回（64 位，避免 JavaScript 精度问题）。
节点包含 `role`、`label`、`value`、`bounds`（单位 egui point）、
`numeric_value`、`actions`、`focused`、`disabled`、`toggled` 等字段。

## 接口 ##

### `GET /` 或 `GET /help`

返回接口说明和示例。

### `GET /health`

第一次调用即完成远程控制确认，并进入按需渲染模式；按 F7 退出后再次调用会重新进入。
返回 `confirmed`、`active`、帧号、是否已经拿到组件树、节点数量、面板是否可见。

```sh
curl http://127.0.0.1:27182/health
```

```json
{"ok":true,"confirmed":true,"active":true,"frame":123,"tree_ready":true,"visible":true,"nodes":124}
```

### `GET /tree`

读取当前帧的完整组件树。

可选查询参数（会过滤节点）：

- `id` - 节点 id
- `label` / `text` - 标签或显示文本
- `context` - 节点前面相邻兄弟节点的文字（用来定位表单里的输入框）
- `role` - 例如 `Button`、`CheckBox`、`Slider`、`SpinButton`
- `action` - 例如 `click`、`set_value`
- `value` - 节点的 value
- `index` - 多个匹配时取第 n 个（从 0 开始）
- `contains` - `1`/`true` 时 label/context/value 使用子串匹配

```sh
curl http://127.0.0.1:27182/health   # 先确认一次
curl 'http://127.0.0.1:27182/tree'
curl 'http://127.0.0.1:27182/tree?role=Button&label=%E9%87%8D%E7%BD%AE'
curl 'http://127.0.0.1:27182/tree?role=SpinButton&index=0'
curl 'http://127.0.0.1:27182/tree?context=%E9%80%9F%E5%BA%A6'
```

### `POST /action`

操作组件树中的组件。请求体：

```json
{"action": "click", "target": {"label": "重置"}}
```

`action` 支持：

- `click`、`focus`、`blur`
- `set_value`，配合 `value`（数字或字符串）
- `increment`、`decrement`
- `show`、`hide`、`toggle`（显示/隐藏调试面板，不需要 target）

`target` 支持四种写法：

```json
"12847737717538159489"
{"label": "冻结时间"}
{"context": "速度"}
{"role": "Button", "index": 0}
```

也支持省略 `target`，直接把 `id`/`label`/`context`/`role` 放在请求体顶层。

egui 的表单里，标签和输入框常常是兄弟节点：`ui.label("速度")` 和
紧跟其后的 `DragValue` 是两个独立组件，`DragValue` 自己的 label 可能只是单位
`m/s`。因此按 `label` 查找时，先匹配节点自身文字；找不到可交互控件时，
会回退到前一个兄弟节点的文字（节点 JSON 里的 `context` 字段）。
`context` 只用于回退，不会把相邻的“隐藏 (F1)”误判成“重置”。

多个节点匹配时请求会返回候选列表，需要补充 `role` 或 `index`。

```sh
# 冻结时间复选框
curl -X POST http://127.0.0.1:27182/action \
  -d '{"action":"click","target":{"label":"冻结时间"}}'

# 相机 X 坐标
curl -X POST http://127.0.0.1:27182/action \
  -d '{"action":"set_value","target":{"label":"X m"},"value":100}'

# 显示调试面板
curl -X POST http://127.0.0.1:27182/action -d '{"action":"show"}'
```

成功时返回被操作节点的最新快照（`node`），失败时返回
`{"ok":false,"error":{"code":"...","message":"..."}}`。
组件树被隐藏时，节点操作会返回 `action_failed`，先调用 `show` 或 `toggle` 即可。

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
