# 词库与个人数据管理

[← 返回首页](../README.md) · 相关：[安装与部署](install.md) · [配置参考](config.md) · [自定义教程](customize.md)

pliers 将词库资产拆分为独立的分类词包存放在 `~/.local/share/pliers/packs/`，并把你的个人习惯单独存放在 `~/.local/share/pliers/user.db`。**增删或升级词库不会丢失个人词频与自造句**。

## 1. 使用 `pliers dict` 管理词包

在终端直接运行 `pliers dict` 即可打开全屏交互式词包管理面板：

* `↑` / `↓` 或 `j` / `k` 浏览词包（右侧实时展示来源、词数与状态）
* `Space`：切换启用 / 停用（未安装的词包按空格直接下载并启用）
* `i` / `I`：下载安装当前词包 / 下载全部词包
* `u` / `U`：按 `.sha256` 增量更新当前词包 / 更新全部已安装词包
* `d` / `D`：删除当前词包 / 删除全部词包
* 修改启用列表后，正在运行的输入法会**自动热重载**生效。

也可以用非交互子命令操作（适合脚本或自动化）：

```bash
pliers dict list                                 # 查看全部词包及安装/启用状态（支持 --json）
pliers dict install cn-wanxiang cn-emoji         # 安装指定词包（或 install all）
pliers dict update                               # 按 sha256 增量更新全部已安装词包（已是最新自动跳过）
pliers dict enable / disable <包名>              # 启用或停用已安装词包
pliers dict remove <包名>                        # 删除本地词包文件
```

### 下载镜像与离线校验

词库下载、解压与 SHA-256 校验全部由内置纯 Rust 引擎完成（无需依赖 `curl`、`zstd` 或 `sha256sum`）。默认直连 GitHub Release，失败时自动切换内置镜像（`ghproxy` / `gh-proxy`）并支持断点续传；也可手动指定源：

```bash
pliers dict install cn-wanxiang --mirror ghproxy
pliers dict install cn-wanxiang --url https://内网地址/cn-wanxiang.db.zst
pliers dict install cn-wanxiang --url file:///mnt/usb/cn-wanxiang.db.zst
```

## 2. 官方词包一览

默认初始化组合为：**万象拼音主词库 (`cn-wanxiang`) + 中文维基百科 (`cn-zhwiki`) + 中文统计语言模型 (`cn-lm`) + 彩绘 Emoji (`cn-emoji`) + 通用英文 (`en-common`) + 4 个技术英文词包**。

> 主词库（`cn-wanxiang` / `cn-ice` / `cn-base`）建议三选一启用，不需要同时叠加；`cn-ext` / `cn-tencent` / `cn-others` 仅作为白霜主词库（`cn-base`）的扩展包使用。

| 词包 ID | 类型 | 上游来源 | 许可 | 说明 |
| --- | --- | --- | --- | --- |
| `cn-wanxiang` | 中文主库 | [rime_wanxiang](https://github.com/amzxyz/rime_wanxiang) | CC-BY-4.0 | **默认推荐**：现代词频与多音字调优，覆盖全面 |
| `cn-ice` | 中文主库 | [rime-ice](https://github.com/iDvel/rime-ice) | GPL-3.0 | 雾凇拼音，词表纯净、社区活跃 |
| `cn-base` | 中文主库 | [rime-frost](https://github.com/gaboolic/rime-frost) | GPL-3.0 | 白霜核心单字与基础词库（可搭配 `cn-ext` / `cn-tencent` / `cn-others`） |
| `cn-zhwiki` | 中文扩展 | [fcitx5-pinyin-zhwiki](https://github.com/felixonmars/fcitx5-pinyin-zhwiki) | CC-BY-SA | 中文维基百科专有名词（科技/人名/影视/地名，自动温和限权不压日常词） |
| `cn-lm` | 语言模型 | [fcitx/libime](https://github.com/fcitx/libime) (`lm_sc.arpa`) | LGPL-2.1+ | **默认推荐**：百万级统计中文二元搭配模型，大幅提升整句连打准确率与冷启动联想（所有主词库共用） |
| `cn-emoji` | 中文/英文 | 内置离线词表 | MIT / Apache-2.0 | 中英文关键词触发常用彩色 Emoji（全拼/双拼/英文均可用） |
| `en-common` | 英文主库 | [FrequencyWords](https://github.com/hermitdave/FrequencyWords) + 开发词 | CC-BY-SA-4.0 | 通用英语高频词 + 常用开发术语（约 2 万词） |
| `en-os` | 英文扩展 | 内置离线词表 | MIT / Apache-2.0 | 系统与平台专有名词（Linux / NixOS / iOS / macOS / Wayland…） |
| `en-dev` | 英文扩展 | 内置离线词表 | MIT / Apache-2.0 | 编程与开发工具词（Rust / TypeScript / Docker / Kubernetes…） |
| `en-ai` | 英文扩展 | 内置离线词表 | MIT / Apache-2.0 | AI 与大模型术语（Claude / Gemini / LLM / RAG / PyTorch…） |
| `en-acronyms` | 英文扩展 | 内置离线词表 | MIT / Apache-2.0 | 常用技术缩写（API / HTTP / JSON / SSH / SQL…） |

## 3. 导入自定义词表与构建五笔库

### 导入本地词表或自定义语言模型

支持标准 Rime `.dict.yaml`（含万象带声调/辅助码格式，自动归一化）以及纯文本词表：

```bash
# 导入自定义中文拼音词包
pliers dict import my-terms ./my.dict.yaml --kind pinyin

# 导入自定义英文词包（每行一个词，保留大小写）
pliers dict import my-en ./words.txt --kind english

# 从 ARPA 模型（如 fcitx/libime 的 lm_sc.arpa）或自定义 TSV 本地构建统计语言模型词包
pliers-dict --arpa lm_sc.arpa --out ~/.local/share/pliers/packs/pinyin/cn-lm.db
pliers-dict --bigram my-bigram.tsv --out ~/.local/share/pliers/packs/pinyin/cn-lm.db
```

### 构建五笔 / 郑码 / 仓颉码表库

码表库独立保存在 `~/.local/share/pliers/wubi.db`，与拼音词库互不影响。准备好每行 `词<TAB>码[<TAB>权重]` 的码表文本后执行：

```bash
pliers dict build wubi ./wubi86.txt                   # 默认 scheme 为 wubi
pliers dict build wubi ./zhengma.txt --scheme zhengma # 其他码表需与 scheme.name 一致
```

也可以自行从上游语料本地构建拼音整库（需安装 `pliers-dict`）：

```bash
pliers dict build pinyin              # 下载白霜语料并构建 pinyin.db
pliers dict build pinyin --refresh    # 重新拉取最新语料
```

> 小型或中型自定义码表也可以直接挂载纯文本 `.txt` 文件免构建运行，详见 **[docs/customize.md](customize.md)**。

## 4. 个人学习数据与隐私（`pliers user`）

你的个人选词词频、自造句与相邻搭配保存在 `~/.local/share/pliers/user.db`：

* **隐私保护**：文件及 WAL 旁路文件权限自动收紧为 `0600`（仅当前用户可读）；在密码框、PIN 框与无痕敏感输入框内自动暂停写入；启动时自动淘汰超过 90 天的一次性陈旧记录并限制表体积上限。
* **多音字按码隔离**：中文选词按 `(输入码, 词)` 独立记录（`user_code_word`），在 `ne` 下高频选「呢」不会污染 `ni` 下的「你」。
* **随时查看与清理**：运行 `pliers user` 打开交互管理面板，或使用命令行：
  ```bash
  pliers user stats                 # 查看词频 / 自造句 / 搭配 / 黑名单条数与文件大小
  pliers user prune                 # 淘汰陈旧记录并 VACUUM 压缩回收磁盘明文页
  pliers user clear bigrams         # 仅清空相邻词搭配（隐私敏感度最高）
  pliers user clear words           # 仅清空个人词频，排序恢复词库默认
  pliers user clear all --yes       # 清空全部个人数据并物理擦除释放页
  ```

## 5. 验证词库效果：`pliers lookup`

修改词库或切换词包后，无需切换窗口，直接在终端试打查看每步候选与耗时（内部使用 `user.db` 临时副本，绝不写脏你的个人词频）：

```bash
pliers lookup nihao
pliers lookup uihz -l flypy       # 按小鹤双拼试打
pliers lookup nihao --json        # 输出 JSON 供脚本处理
```

## 许可

* `pliers` 代码本体采用 **MIT / Apache-2.0** 双许可。
* Release 预构建的中文/英文词库资产按各自上游许可分发（万象 CC-BY-4.0、白霜/雾凇 GPL-3.0、zhwiki CC-BY-SA、FrequencyWords CC-BY-SA-4.0），构建脚本公开于 `.github/workflows/dict.yml`；如不希望引入第三方分发资产，可通过 `pliers dict build` 本地自建。
