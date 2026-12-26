# pliers（钳子）

一个从零手写的 Wayland 中文输入法：全拼 / 双拼 / 五笔，整句候选，中文模式下还能补全英文单词。
敲 `nihao` + 空格 → 「你好」；`hel` + 空格 → `help`。

![候选框：你好、拟好、你、尼、逆……](docs/assets/popup.png)

## 快速上手

```bash
nix run github:rendaoer/pliers-ime -- init   # 或：cargo install pliers-ime && pliers init
pliers doctor                                # 自检（缺少词库时会引导下载）
pliers                                       # 启动输入法，打 nihao + 空格试试
```

`pliers init` 是交互式向导（选方案、键位、候选数，写配置并可选下载词库）。
完整安装、NixOS / Home Manager 部署和排错见 **[docs/install.md](docs/install.md)**。

## 特性

* **多种输入方案与自定义输入法**：内置全拼（支持模糊音）、双拼（自然码 / 小鹤 / 微软）、五笔 / 码表，支持通过 `~/.config/pliers/schemes/*.toml` 定义自定义输入法（内联/纯文本/SQLite 码表、自定义双拼键位、满码自动上屏）
* **中英混输与分类词包**：内置万象 / 雾凇 / zhwiki / 技术英文分类词包与 `cn-emoji` 彩绘表情词包（支持全拼/双拼/英文直出 Noto Color Emoji），精确英文词优先、大小写混合保留选词框、支持 `pliers dict` 交互管理
* **高效输入工具箱**：
  * **以词定字**：组词中 `[` 取首字、`]` 取尾字，告别生僻单字翻页
  * **自定义短语与动态模板**：`snippets.toml` / `[snippets]` 热重载，内置 `时间` / `日期` / `星期` / `uuid` / `iso` 与 `{date}`/`{uuid}` 动态模板
  * **内联计算器 & 符号面板**：`=` 触发四则/幂运算与中文金额大写（`=128*36`），`/` 触发箭头/数学/序号/希腊字母等特殊符号并自动兼容 `/etc/nixos` 路径原文
  * **编码内光标编辑 & 离线简繁**：`←`/`→`/`Home`/`End` 直接在预编辑串中插删改字，`Tab`/`Shift+Tab` 逐个选词、`↑`/`↓`/`PgUp`/`PgDn` 整页翻页（均支持自由配置）；内置离线简繁一键切换（与简体共用学习词频）与可选盘古之白（`engine.auto_space`，默认关）
* **原生 Wayland 渲染与自定义皮肤**：无 GUI 框架，默认 `auto` 浅/深色跟随系统主题 + 7 套内置主题与自定义皮肤，支持全彩位图 Emoji 与多字体缺字过滤（无豆腐块）
* **系统托盘与隐私保护**：自动注册 `StatusNotifierItem`（Noctalia / waybar / KDE），左键切中英文、右键改配置；`user.db` 自动收紧 `0600` 权限，密码框与无痕窗口自动暂停学习
* **命令行工具与 Nix 支持**：提供 `init` / `doctor` / `status` / `lookup` / `dict` / `user` / `scheme` / `skin` / `config` / `set`，内置 flake 与 Home Manager 模块

## 文档

| 文档 | 内容 |
| --- | --- |
| [docs/install.md](docs/install.md) | 安装与部署：Nix / crates.io / 源码构建、词库下载与排错 |
| [docs/usage.md](docs/usage.md) | 按键表、中英文切换、中文标点、托盘菜单、分段上屏与 `Del` 语义 |
| [docs/config.md](docs/config.md) | `config.toml` 配置项、`pliers set` / `config set`、自动重读 |
| [docs/customize.md](docs/customize.md) | 自定义教程：如何制作自定义输入法（码表/双拼/模糊音）与自定义皮肤 |
| [docs/dictionary.md](docs/dictionary.md) | 词库文件布局、下载镜像、自建词库、表结构与 SQL 维护 |
| [docs/nix.md](docs/nix.md) | flake 安装、Home Manager 模块与 NixOS 配置 |
| [docs/ranking.md](docs/ranking.md) | 选词排序原理、整句 Viterbi 与回归测试 |
| [docs/internals.md](docs/internals.md) | 代码结构（workspace 划分）、Wayland 协议、查询与候选框实现 |
| [docs/testing.md](docs/testing.md) | 单元测试、`PLIERS_DEBUG` 与 mock 合成器场景 |
| [docs/pitfalls.md](docs/pitfalls.md) | 实测踩坑记录与已知不足 |

## 许可

* **代码**：[MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE)
* **拼音词库**（Release 中的 `pinyin.db.zst`）：**GPL-3.0**（衍生自 [rime-frost](https://github.com/gaboolic/rime-frost)）→ 见 [docs/dictionary.md](docs/dictionary.md#许可)
* **英文词表**（`english.db.zst` 与内置兜底）：**CC-BY-SA-4.0**（词频来自 [FrequencyWords](https://github.com/hermitdave/FrequencyWords)）→ 见 [data/README.md](crates/pliers-engine/data/README.md)

> crates.io 上 `pliers` 已被占用，因此包名为 `pliers-ime`，命令行工具仍为 `pliers`。
