# AGENTS.md

- 不用担心破坏序列化格式，序列化仅在运行时被使用
- README 只允许编辑模块索引部分，其他部分不允许自行编辑
- 不使用 clippy 检查，本项目不使用
- `Debug` 和 `Clone` 等 Trait derive 不可随意添加，每个 derive 必须要有足够的实际意义
