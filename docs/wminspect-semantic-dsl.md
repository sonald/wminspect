# wminspect 语义决策设计

**设计提案 v0.1**　·　2026-12-23　·　Linux / X11　·　基于 [sonald/wminspect @ beba882](https://github.com/sonald/wminspect/tree/beba882c03fbb730a41520e7c5bc71ba2a26c590)

设想你打开 `docker-compose.yml` 后，编辑器窗口从监控列表里消失了。原因藏在一条看似合理的规则里。为了排除桌面停靠栏，规则把所有标题中带 `dock` 的窗口都排除了。一个文件名改变了调试工具对窗口身份的判断。

本提案让 wminspect 先识别窗口所属的应用，再结合窗口本身和近期事件判断它的用途。用户可以把判断结果当作普通属性来过滤、标记和保存事件。每个结果都能说明用了哪些输入，也能在证据不足时保留疑问。

### 两个编辑器窗口，三个不同的问题

假设两个窗口都属于 Mousepad。窗口 A 的标题是 `docker-compose.yml — wminspect`，窗口 B 只显示 `Untitled`。用户本次指定要排查 wminspect 的窗口过滤问题。

| 问题 | 窗口 A | 窗口 B |
|---|---|---|
| 对应哪个应用？ | Mousepad | Mousepad |
| 这个窗口在做什么？ | 很可能在编辑配置文件 | 可能在编辑新文档 |
| 与当前排查有关吗？ | 标题提供了项目线索 | 证据不足，保留在视图中 |

> **第一版先解决应用识别和可解释过滤。** 识别窗口所属应用、使用应用分类筛选窗口，都可以在本地完成。只有规则明确要求理解语义且现有事实不足时，运行时才考虑调用模型。

### 交付边界与阅读顺序

本文面向独立的 X11 检查工具。首版只改变 wminspect 自己的观察视图和记录，不改变桌面焦点、窗口堆叠或应用进程。原生 Wayland 采集留作独立议题。

| 关注点 | 对应章节 |
|---|---|
| 产品定位、上下文归属 | 第 1、2 节 |
| 窗口属性、桌面条目、匹配证据 | 第 3 至 5 节 |
| 规则写法、未知值、诊断场景 | 第 6 至 9 节 |
| 执行、回放、Rust 改造、验收 | 第 10 至 15 节 |

除明确标为现状或实测的内容外，文中的语法、命令、接口和默认值均为提案。现有版本不能直接运行 v2 示例。

## 01　Smart Software 在调试工具中的含义

[The Case for Smart Software](https://dev.to/swyx/the-case-for-smart-software-329f) 和 [The Jev Revolution](https://latent.space/p/jev-revolution/) 讨论了一种开发方式。开发者把难以穷举的局部判断交给模型，并在程序中规定输入、返回类型、调用时机和后续操作。这里采用这一工作定义。它不要求使用某个模型，也不要求用户先打开聊天框。

以“只看需要用户处理的对话框”为例。程序能观察到窗口映射、读取声明的窗口类型，并尝试关联应用。它较难靠固定词表区分“复制中”“覆盖已有文件？”和“保存失败”。在这一处增加一个有边界的判断，就能让现有过滤器表达用户真正关心的条件。

| 计算 | 谁负责 | 输出示例 |
|---|---|---|
| 读取可观察的事实 | X11 采集器 | `wm.type = DIALOG` |
| 关联桌面条目 | 本地索引与匹配规则 | `app.id = "org.xfce.mousepad.desktop"` |
| 解释对话框用途 | 规则优先，必要时模型选择 | `intent = overwrite` |
| 决定如何显示和留证 | 用户编写的规则 | 在输出中高亮，保留前后事件 |

### 现有代码给出的起点

[clean-monitor](https://github.com/sonald/wminspect/blob/beba882c03fbb730a41520e7c5bc71ba2a26c590/sheets/clean-monitor.rule) 和 [special-windows](https://github.com/sonald/wminspect/blob/beba882c03fbb730a41520e7c5bc71ba2a26c590/sheets/special-windows.rule) 共享十个标题模式，分别排除和选入特殊窗口。[X11 层](https://github.com/sonald/wminspect/blob/beba882c03fbb730a41520e7c5bc71ba2a26c590/src/platform/x11.rs#L109-L200) 还维护了一套启发式判断，`--no-special` 会在 DSL 求值前排除窗口。只添加一条新的 DSL 规则无法挽回已经被排除的窗口。

[过滤器](https://github.com/sonald/wminspect/blob/beba882c03fbb730a41520e7c5bc71ba2a26c590/src/dsl/filter.rs#L12-L68) 把条件编译成同步布尔闭包。多条 `: filter` 都要满足才保留窗口。`pin` 可以解析，但当前路径没有执行置顶显示，[刷新布局](https://github.com/sonald/wminspect/blob/beba882c03fbb730a41520e7c5bc71ba2a26c590/src/core/state.rs#L36-L41) 还会清空已有标记。

### 第一条设计原则

能从协议确定的事实直接读，能由规则判断的条件直接算。把不确定性保留在有名字、有输入和有返回类型的属性上。模型只能返回声明范围内的值或弃权，不能生成并执行动作。这样才能单独看出误判究竟来自采集、匹配、模型还是规则。

### 用户能看到什么

下面是 `--explain` 的预期输出。即使关闭模型服务，仍能查明这次为什么保留窗口。

```text
window 0x42    title="docker-compose.yml — wminspect"
role           application   source=explicit NORMAL, override_redirect=false
action         show          rule=ordinary    model_calls=0
```

## 02　上下文从哪里来

之前示例中的项目清单和主题是手工写入的示例。wminspect 无法仅凭窗口系统得知几个仓库属于同一个计划。这里把“本次要找什么”和“窗口里有什么线索”分开记录。前者可以很短，后者尽量自动采集。

| 数据 | 来源与启用方式 | 缺失时的行为 |
|---|---|---|
| `window.*`、`wm.*` | 默认读取当前 X11 会话的窗口属性 | 缺失字段保留原因，不填空字符串冒充事实 |
| `app.*` | 本机桌面条目索引，按需关联 | 显示候选或缺失状态，仍能按几何和类型过滤 |
| `session.*` | 在内存中维护活动窗口、映射时间和近期事件 | 记录观察起点，不补造过去的事件 |
| `context.project` | 可选的项目目录、任务描述或配置文件 | 依赖目标的判断返回 `missing_context`，不发模型请求 |
| `binding.*` | 用户给某个窗口实例添加的临时标记，或显式启用的编辑器集成 | 不自动把同一应用的全部窗口归入同一项目 |

### 用户最少需要输入什么

查看普通窗口、对话框和短命窗口时，直接运行监控即可。若想筛选项目窗口，可以只指定一个目录。首版只用目录末级名称填充项目名和别名，后续版本可在明确授权后接收编辑器提供的工作区标识。它不会遍历目录或读取源代码。

```bash
wminspect -m --preset semantic-clean
wminspect -m --project ~/src/wminspect --goal "排查窗口过滤误判"
wminspect -m --context ./wm-debug.toml --explain
```

反复使用的目标可以写成一个可选的 TOML 文件。这里每个值都来自使用者，主题可以省略。

```toml
[project]
name = "wminspect"
aliases = ["wminspect", "wm-inspector"]
goal = "排查窗口过滤误判"
topics = ["StartupWMClass", "X11 reparenting"]
```

同名字段由命令行覆盖配置，列表整体替换。`--project` 更换项目时清掉旧项目的别名和主题。窗口绑定描述归属，不会改变全局目标。前台窗口可以是“刚才在做什么”的参照，不能自动代表“我想做什么”。

## 03　先找到正确的 X11 窗口

当前 [Window](https://github.com/sonald/wminspect/blob/beba882c03fbb730a41520e7c5bc71ba2a26c590/src/core/types.rs#L93-L120) 保存 XID、标题、几何、少量属性与有效位，判等只比较 XID。[刷新逻辑](https://github.com/sonald/wminspect/blob/beba882c03fbb730a41520e7c5bc71ba2a26c590/src/platform/x11.rs#L202-L277) 默认遍历根窗口的直接子窗口。有些窗口管理器会把客户端放进装饰框，直接子窗口便可能是边框。读错对象时，再完善的应用索引也无济于事。

### 采集顺序

1. 先在根窗口选择属性、结构和子结构通知，再读取初始快照。按 WM 支持情况读取 `_NET_CLIENT_LIST`、`_NET_CLIENT_LIST_STACKING` 和 `_NET_ACTIVE_WINDOW`。保留原始窗口树，用于检查边框及未受管的菜单、提示窗等。
2. 区分 `client_xid`、`frame_xid` 和 `transient_for`。从客户端读取身份。缺少 EWMH 客户列表时，结合窗口树和 `WM_STATE` 搜索候选，限制遍历深度，无法确认时标为未知。显式区分客户堆叠顺序和原始树顺序。
3. 在目标窗口上订阅属性变化，再批量读取字段。处理启动期间积压的通知并校正快照。窗口可能在读取前已销毁，保留事件并标注 `snapshot_unavailable`。根窗口的属性订阅不能代替客户端订阅。

### 字段及其可解释范围

| 字段 | 采集来源 | 使用限制 |
|---|---|---|
| `window.title`、`geom.*`、`attrs.*` | `_NET_WM_NAME`，回退 `WM_NAME`，几何和映射属性 | 标题可变。`Viewable` 仍可能被遮挡 |
| `wm.instance`、`wm.class` | `WM_CLASS` 的两个以 NUL 结尾的字符串 | 保留原值和顺序，损坏时记录解析错误 |
| `wm.type`、`wm.modal` | `_NET_WM_WINDOW_TYPE` 列表和 `_NET_WM_STATE` | 保存原始列表与类型来源，区分显式类型和默认推断 |
| `wm.transient_for` | `WM_TRANSIENT_FOR` | 对话关系有别于窗口树父子关系 |
| `wm.gtk_id`、`wm.kde_file` | GTK 和 KDE 的可选提示 | 客户端声明，允许缺失或冲突 |
| `wm.pid`、`wm.host` | `_NET_WM_PID`、`WM_CLIENT_MACHINE` | 远程或不同 PID 命名空间可能指向错误进程 |

协议依据见 [ICCCM `4.1.2](https://www.x.org/releases/current/doc/xorg-docs/icccm/icccm.html)、[EWMH 根窗口](https://specifications.freedesktop.org/wm/latest/ar01s03.html)、[EWMH 客户端](https://specifications.freedesktop.org/wm/latest/ar01s05.html) 和 [Xlib 事件选择](https://www.x.org/releases/current/doc/libX11/libX11/libX11.html)。

在真实 X11 会话中可用 [xprop](https://www.x.org/releases/X11R7.5/doc/man/man1/xprop.1.html) 点选窗口，检查客户端究竟提供了哪些身份线索。

```bash
xprop WM_CLASS _GTK_APPLICATION_ID _KDE_NET_WM_DESKTOP_FILE _NET_WM_WINDOW_TYPE
```

## 04　从桌面条目取得应用信息

`.desktop` 文件描述一个应用入口。一份文件可以对应许多窗口，一个程序也可以安装多个入口。先建立会话可见的条目索引，再从窗口属性中提取查询条件。这样不必在每次窗口移动时扫描磁盘。

### 索引如何建立

按 [XDG Base Directory](https://specifications.freedesktop.org/basedir/latest/) 的优先级，先查 `$XDG_DATA_HOME/applications`，默认是 `~/.local/share/applications`，再查 `$XDG_DATA_DIRS` 中各目录的 `applications`，默认依次为 `/usr/local/share` 和 `/usr/share` 下的目录。忽略相对基目录。使用桌面会话实际导出的路径，支持 [Flatpak](https://docs.flatpak.org/en/latest/conventions.html#desktop-files) 和 [Snap](https://snapcraft.io/docs/reference/interfaces/desktop-interface/) 的宿主入口。

- 递归发现条目。按[规范](https://specifications.freedesktop.org/desktop-entry/latest/file-naming.html)将 `applications/` 下的相对路径中的斜杠换成连字符，保留 `.desktop` 后缀及大小写。不同目录同 ID 取优先项。同一层的 `foo/bar.desktop` 与 `foo-bar.desktop` 冲突，报告歧义。
- 先处理遮蔽，再筛选 `Type=Application`。高优先级的 `Hidden=true` 屏蔽下层同 ID。`NoDisplay=true` 只影响菜单展示，仍可用于匹配。依据见[标准字段定义](https://specifications.freedesktop.org/desktop-entry/latest/recognized-keys.html)。
- 保留 ID、来源、按当前语言选择的名称、通用名称、注释、类别、关键词、图标名、MIME 类型和 `StartupWMClass`。展示名称可能随语言变化，稳定规则优先用 ID 与类别。`Exec`、动作和链接均不执行。

### 实际读取的三个应用条目

| Desktop ID | StartupWMClass | Categories 中的用途 |
|---|---|---|
| `chromium.desktop` | `chromium` | `WebBrowser` |
| `org.kde.kdenlive.desktop` | `kdenlive` | `AudioVideoEditing` |
| `org.xfce.mousepad.desktop` | 未声明 | `TextEditor` |

在本次 Linux 测试环境里，GIO 枚举出 **56** 个桌面应用条目。**16** 个声明了 `StartupWMClass`，**53** 个提供了分类。这个结果只说明本机元数据的覆盖情况，不能换算成窗口识别准确率。复现步骤见第 15 节。

`app.id` 保存桌面 ID。`app.name`、`app.categories`、`app.keywords`、`app.icon` 从匹配项读取。`app.path` 仅供本地解释。索引按 ID 和启动类分别保存候选，分类查询按完整条目匹配，不能用字符串包含代替集合成员判断。

## 05　如何把窗口关联到应用

[KWin](https://github.com/KDE/kwin/blob/a08f0453dc7ce326b125889c615c105c7034615d/src/x11window.cpp#L417-L430) 先读 KDE 提示，再尝试 GTK ID 和 `StartupWMClass`。[GNOME Shell](https://github.com/GNOME/gnome-shell/blob/119761e55a61a56d1098ef1bb402cd7da60bf3cf/src/shell-window-tracker.c#L157-L212) 对 `WM_CLASS` 的 instance 和 class 分别尝试匹配。这两种策略都值得参考。wminspect 作为调试工具，应把冲突也呈现给用户。

### 建议的判定次序

| 优先级 | 查询方法 | 何时填充 `app.id` |
|---|---|---|
| 1　显式标识 | 用 `_KDE_NET_WM_DESKTOP_FILE` 和 `_GTK_APPLICATION_ID` 查询索引，按需补一次后缀 | 可用标识一致且唯一命中。不同明确标识指向不同条目时返回 `ambiguous` |
| 2　启动类 | 对 `StartupWMClass` 先精确查询 instance，再查询 class | 取首个非空层的唯一项。多个同级候选保留全部。较弱证据冲突时列入解释 |
| 3　弱线索 | 大小写折叠、文件名相似、关联主窗、启动序列或同机进程 | 仅显示候选。缺少可靠证据时状态为 `unresolved` |
| 4　无应用 | 已确认的根窗口或窗口管理器装饰框 | `not_applicable`，可单独展示关联客户窗口 |

首版对互相矛盾的显式标识保守处理。只有一个显式 ID 但本机没有该条目时，保留声明与 `entry_missing`，把后续猜测列为候选。已知远程客户端不自动套用本机应用索引。窗口给出的路径只能与已索引的路径比对，不打开它指定的文件。

### 一个容易匹配错的浏览器窗口

假设浏览器与独立网页应用共享 `wm.class = Chromium`，但网页应用的 instance 是 `crx_notes`。若入口 `notes.desktop` 的 `StartupWMClass` 正好是 `crx_notes`，而浏览器入口匹配通用 class，实例证据胜出。若两个入口都写了 `crx_notes`，结果应是 `ambiguous`，不能取扫描顺序中的第一项。

```text
app.status      matched
app.id          notes.desktop
app.source      StartupWMClass(instance)
app.observed    crx_notes
app.alternative chromium.desktop  [class]
```

每个字段带来源、抓取时间与索引版本。`matched` 只表示匹配策略找到了唯一条目。应用声明可以伪造，不能据此授予权限。

## 06　DSL v2 如何描述窗口角色

v2 保留 `all`、`any`、`not` 和 `条件: 动作`。新增命名决策，输入依赖和输出类型在编译时可见。最先受益的是完全不需要模型的查询。例如，按映射状态和应用类别筛选，保留类别未知的窗口并标注。

```text
version 2;
all(
    attrs.map_state=Viewable,
    any(has(app.categories, "TextEditor"),
        has(app.categories, "WebBrowser"))
): filter;
```

### 一份可复用的角色定义

下面是一份提议的 `semantic-clean.rule`。它只把有明确证据的窗口归类。若应用身份缺失，分类器可以看到哪些输入不可用。已声明为正常窗口的编辑器打开 `docker-compose.yml`，第一轮规则就能给出结果。

```text
version 2;
enum Role { application, dialog, notification, tooltip,
            menu, desktop, dock, overlay, other }

decision role: Role {
    when wm.type=DOCK         => dock;
    when wm.type=DESKTOP      => desktop;
    when wm.type=DIALOG       => dialog;
    when wm.type=TOOLTIP      => tooltip;
    when wm.type=NOTIFICATION => notification;
    when any(wm.type=MENU, wm.type=POPUP_MENU,
             wm.type=DROPDOWN_MENU) => menu;
    when all(wm.type=NORMAL, wm.type_source=explicit,
             attrs.override_redirect=false) => application;

    otherwise choose("判断窗口在桌面上的角色",
        inputs=[window.title, wm.class, wm.instance,
                attrs.override_redirect, app.categories],
        options=Role);
}

attrs.map_state=Viewable: filter;
rule ordinary {
    match role=application;
    on_unknown show;
    action filter;
}
```

`when` 按顺序取第一个明确成立的分支。窗口没有的属性不会让分支成立，这样的分支跳过并记录原因。读取失败、问题没有回答时，分支可能成立也可能不成立，不能当作不成立跳过：它的取值和后面分支的取值都算可能，直到查明为止。`otherwise` 允许弃权。若无法获得模型，保留可见且角色未定的窗口，展示未决标记。`other` 表示证据足够且不属于前面的类别。

## 07　如何组合任务、用途和评分

三个原语共用一个输入约束。模型只能看到 `inputs` 里声明且经过本地策略允许的字段。布尔判断适合决定是否相关，枚举适合选择用途，评分适合排序。对同一个窗口，这三个问题需要的证据各不相同。

```text
enum Purpose { programming, debugging, reading,
               communication, entertainment, other }

decision purpose: Purpose = choose("判断窗口当前的主要用途",
    inputs=[role, window.title, app.categories, app.keywords],
    options=Purpose);

decision related: Bool requires context.project {
    when binding.project=context.project.name => true;
    otherwise decide("现有证据能否支持与本次项目有关？证据不足则弃权",
        inputs=[window.title, app.categories, context.project]);
}

decision distraction: Score requires context.project =
    score("估计该窗口打断当前任务的程度",
        inputs=[purpose, session.previous_active.title,
                window.title, context.project.goal]);

all(role=application, any(purpose=programming,
    purpose=debugging)): highlight;
all(related=true, role=dialog): pin;
all(attrs.map_state=Viewable, distraction>0.8): highlight;
```

下列约束适用于这个片段及其引用的第 6 节角色定义。`requires` 指定前置条件。目标缺失时直接返回 `Unknown(missing_context)`。若评分必须依赖具体目标文本，可将前置条件收紧为 `context.project.goal`。为不同任务重用同一区间前，先校准评分。这里的 0.8 只是示例阈值。

### 同一个浏览器，三种结果

| 本次目标 | 观察到的标题 | 合理输出 |
|---|---|---|
| 未提供 | `X11 Window Properties` | `related` 缺少参照，零次调用 |
| 排查窗口身份识别 | `WM_CLASS — ICCCM` | 有相关证据，允许判为相关 |
| 排查窗口身份识别 | `New Tab` | 知道应用是浏览器，主题仍然未知 |

用户切换目标后，`related` 和 `distraction` 失效。`app.id`、`role` 和不引用项目的 `purpose` 可以继续使用。切换前台窗口时，`session.previous_active` 取切换之前冻结的值，避免拿新窗口和它自身比较。

## 08　未知值、过滤和动作

把未返回的模型判断转成 `false` 会改变规则含义。比如 `not(role=notification)` 在推理完成之前就会排除通知的可能。DSL 采用三值逻辑。运行时另外记录未知的原因，调度器据此决定是否继续等待。

| 表达式 | 结果 | 调度行为 |
|---|---|---|
| `not(Unknown)` | Unknown | 保留缺失或等待原因 |
| `all(False, x)` | False | 不为这条规则请求 x |
| `any(True, x)` | True | 不为这条规则请求 x |
| `all(True, Unknown)` | Unknown | 仅等待可补全的输入 |
| `any(False, Unknown)` | Unknown | 同上 |

### 求值状态与展示策略

`Pending` 表示正在采集或计算，`Ready(value)` 表示已有合法值，`Unknown(reason)` 用于缺失、歧义和弃权，`Failed(error)` 记录超时或服务错误。除 `Ready` 外的三种状态在逻辑运算时均产生 Unknown。模型返回未声明的枚举、非有限数或超出 [0, 1] 的评分时，拒绝结果并记录协议错误。

| 动作 | 命中时 | 未知或失败时 |
|---|---|---|
| `filter` | 作为保留条件，多条规则取交集 | 默认 `show` 并标注。可逐条设置 `on_unknown hide` |
| `pin` | 在输出的关注区跟踪这个窗口实例，历史记录保留标签 | 不新增标记。规则失效后撤销自动标记 |
| `highlight` | 高亮当前匹配的行或事件 | 不高亮，解释区可见原因 |
| `capture`、`save_trace` | 记录限定区间内的观察证据 | 不触发持久写入。候选区间先暂存在内存 |

先应用明确的过滤条件，再对保留项应用显示动作。`pin` 不绕过过滤，不改变 X11 的堆叠次序。手工标记和规则标记分开保存，窗口销毁时结束实时跟踪。事件取证基于过滤前的事件流，避免目标消失后无法查因。

### 单次查询如何结束

单次查询使用总截止时间，超时后输出当前快照、未决原因和计数。监控模式先展示事实，再增量更新标签。`--explain` 可以显示窗口属性来源、命中分支、模型版本、缓存状态和动作理由。输出可检查的证据，不要求模型给出内部推理过程。

## 09　三个需要历史的调试场景

**焦点突然跳走。** 编辑器处于活动状态，更新窗口映射后成为活动窗口，几十毫秒后又消失。此时可以确定活动窗口发生了切换，但用户可能主动点击过更新程序。先记录事实，再给出可复核的诊断假设。

```text
on active_window_changed {
    let h = events.last(2s);
    let why = choose("解释这次活动窗口切换，证据不足则弃权",
        inputs=[previous, current, h, session.user_time_hint],
        options=[user_switch, dialog, suspected_focus_steal,
                 closed, wm_recovery, other]);
    when why=suspected_focus_steal {
        capture(before=2s, after=1s);
        highlight(current);
    }
}
```

用根窗口 `_NET_ACTIVE_WINDOW` 的变化触发。`_NET_WM_USER_TIME` 有时在代理窗口上，可能缺失或陈旧。只作为辅助时间线索，缺少它不能证明用户没有操作。默认不采集按键、鼠标内容。输出用“疑似抢焦点”，附上切换顺序和证据缺口。

**窗口尺寸反复变化。** 对同一实例统计 500 ms 内的 `ConfigureNotify`。超过 10 次时，检查尺寸是否在几组数值间往复，结合尺寸约束区分拖动、动画和疑似布局冲突。次数只是候选触发条件。独立观察器通常只看得到结果。要证实客户端请求与 WM 决策冲突，需要 WM 侧日志。[重定向事件选择具有排他性](https://www.x.org/releases/current/doc/libX11/libX11/libX11.html)，检查器不抢占 WM 的事件掩码。

**弹窗一闪而过。** 已观察到创建且在 300 ms 内销毁的窗口，用最后快照和销毁前的历史分类。初始枚举时已存在的窗口没有可靠创建时间，只能报告观察时长。

```text
on destroy {
    when lifetime<300ms {
        let kind = choose("识别短暂窗口",
            inputs=[last_snapshot, events.of(window).last(1s)],
            options=[tooltip, menu, notification, error_dialog, other]);
        when kind=error_dialog { save_trace(); }
    }
}
```

保存范围锚定在事件发生时。`save_trace()` 默认取触发前一秒至销毁事件。若只看到了创建和销毁，连标题都未读到，就保留这些事实并标记缺失，不能事后重建窗口内容。

## 10　执行器如何避免重复推理

[现有监控循环](https://github.com/sonald/wminspect/blob/beba882c03fbb730a41520e7c5bc71ba2a26c590/src/platform/x11.rs#L418-L498) 在关注的事件到来时重新获取窗口并遍历过滤器。如果桌面有 50 个窗口，每秒收到 60 次几何变化，每次都对每个窗口调用一次模型，理论上会产生每秒 3,000 个请求。这个数字是工作量推演。当前版本没有这种模型调用。

### 编译阶段建立依赖关系

把每个命名决策编译成节点。节点记录结果类型、读取字段、前置条件、分支、提供方和版本。规则只读这些节点的当前值。编译时拒绝循环依赖，并为每个字段建立反向索引。运行时只订阅当前分支实际需要的输入。

| 输入发生变化 | 需要重算 | 可以继续使用 |
|---|---|---|
| 位置 `geom.x` | 位置相关的普通谓词 | 第 6、7 节全部语义属性 |
| `window.title` | 用到标题的判断及受影响下游 | 已由显式类型决定的角色、应用匹配 |
| `wm.instance` | 重新解析应用，检查相关字段是否变化 | 只读几何的规则 |
| 目标文件热更新 | 重新校验并替换目标，重算相关性和干扰评分 | 应用身份和角色 |
| 一条桌面条目更新 | 重新核对涉及其 ID 或启动类的候选 | 其他应用的判断 |

### 运行时各部分如何协作

1. **采集线程**独占 XCB 连接，使用连接文件描述符与唤醒句柄处理事件、采集请求和退出。先排空 XCB 已缓存的事件，再等待新的就绪通知。只把有归属的快照与增量送往状态线程。
2. **状态线程**串行接收窗口事件、配置变更、模型回执和定时器。先求值低成本条件，跳过已能确定的分支。在锁外安排语义请求。空闲桌面收到模型回执时也能立刻刷新。
3. **推理工作线程**合并相同请求，按提供方、模型和数据权限分批。实时请求允许合并未开始的旧版本，历史取证保留相应快照。队列满时返回 `overloaded` 并累积可见计数。
4. **视图与历史**分开消费结果。实时视图只接受仍匹配的版本。事件历史按原始请求回填。下游只在依赖的值或状态改变时重新求值。

时间窗口过期也会改变计数。即使没有新的 X11 事件，定时器仍需推进 `last(500ms)`、查询截止时间和取证区间。

## 11　迟到的结果属于哪个窗口

窗口实例、语义输入以及某次请求的接收方，各自有不同的生命周期。下面是使用模拟事件和固定回执运行的调度实验。只测试回执归属和去重，未运行真实的 X11 客户端或推理模型。

| 相对时间 | 观察到的变化 |
|---|---|
| 0 ms | `0x42` 第一代，标题为 `Save changes to main.rs?`，提交分类 |
| 4 至 80 ms | 同一窗口连续移动 20 次，分类输入未改变 |
| 100 ms | 第一代销毁，事件记录中保留快照 |
| 130 ms | `0x42` 第二代，标题为 `Copying files`，提交新分类 |
| 160 ms | 第二代先收到 `progress` |
| 200 ms | 第一代才收到 `save_changes` |

| 策略 | 请求数 | 第二代最终标签 |
|---|---:|---|
| 每次刷新提交，回执只看 XID | 22 | `save_changes`，错误 |
| 只合并相同输入，回执仍只看 XID | 2 | `save_changes`，错误 |
| 合并相同输入，回执校验实例和输入版本 | 2 | `progress`，正确 |

### 缓存键和回执校验要分开

**计算结果能否复用**取决于决策定义、模型与参数、输入投影、相关上下文、权限和脱敏策略。只对声明为可复用的判断按这些内容生成缓存键。状态、来源或缺失原因会影响判断时也纳入投影。请求缓存限于当前会话，失败只作短暂退避。

**谁还在等这个结果**取决于会话、XID、实例代数、节点订阅版本和请求编号。销毁或断线重连使旧实例失效。只移动位置不会推进无关节点的输入版本。一个请求可以服务多个仍然有效的订阅者。

标题先后为 A、B、A 时，仅比较标题无法区分两次 A。新订阅可以明确复用同一份合法缓存，旧请求却没有权限自行覆盖新订阅。历史按原事件编号保存第一代的 `save_changes`，实时视图只显示第二代的 `progress`。

## 12　记录、回放和用户纠正

排查误判时，开发者需要回答三个问题。程序当时看到了什么，哪些信息到达得太晚，同样的证据换一条规则会有什么结果。仅保存最终标签或屏幕输出无法回答这些问题。

### 事件与决策记录

| 记录 | 最少保存内容 |
|---|---|
| 会话头 | 格式版本、规则和模型标识、字段权限、时间基准、上下文版本 |
| 窗口事件 | 事件序号、接收时间、可用的服务器时间、窗口实例、字段增量和缺失原因 |
| 决策 | 请求编号、输入版本、缓存命中、返回值、完成或超时的实际交付顺序 |
| 输出 | 本轮看见的事件边界、定时器触发、命中规则、动作和去重标识 |

X11 服务器时间和本地单调时间分开记录。取证窗口按本地单调时间定位。条件可能依赖多个事件，所以回放还要保留一次求值实际看见的事件范围。建议第一版用带版本的 JSONL，周期性记录完整快照以便定位。

```bash
wminspect replay session.jsonl --explain
wminspect replay session.jsonl --rules candidate.rule --rejudge
wminspect teach 0x3400021 role=overlay
```

`replay` 按记录交付事件、定时器和历史回执，禁止联网、重调模型或重复写外部动作。`--rejudge` 使用新规则另存比较结果。需要的原始输入已被删减时，标出不可重算的样本，不能从当前桌面补齐过去。

### 用户如何教会规则识别输入法候选窗

`teach` 在当前会话解析窗口实例，展示快照供确认，保存该时点的证据与标签。若 XID 已复用或窗口已销毁，要求按历史事件 ID 纠正。重复纠正可以产生候选条件，例如 `wm.class="fcitx5"` 与 `attrs.override_redirect=true` 同时成立。先在不同会话的保留集上检查误报和漏报，再由用户选择是否写入规则。保留旧版本以便撤销。

### 数据默认留在哪里

默认仅用本地内存。远程推理和文件写入须由用户显式启用，规则文件无权开启。显式启用记录时，先展示保留字段和保存位置，文件仅当前用户可读。默认裁减标题、路径和任务文本。完整复算需要用户明确选择保留必要输入。模型只收投影后的数据，标题和桌面文件内容都作为不可信文本处理。

## 13　Rust 实现和格式兼容

沿用仓库现有模块边界。让 v1 的普通过滤规则继续走闭包，v2 在外层增加可读取命名属性的求值器。单一状态线程修改窗口记录，工作线程只收到不可变的输入投影。下列签名展示设计边界，省略了业务类型定义。

```rust
struct WindowKey { session: u64, xid: u32, generation: u64 }
struct Subscriber {
    window: WindowKey, node: NodeId, revision: u64, event: EventId,
}
enum ValueState<T> {
    Pending(RequestId), Ready(T), Unknown(Reason), Failed(ProviderError),
}
trait DecisionProvider: Send + Sync {
    fn submit(&self, batch: Vec<Request>) -> Result<(), QueueError>;
}
// 工作线程用独立通道交付 Completion，包含 request_id 和类型化结果。
```

| 模块 | 实现任务 |
|---|---|
| `platform/x11.rs`、`core/types.rs` | 按客户端实例采集可选属性。维护字段来源和快照。单独处理树、客户列表及重挂父窗口 |
| `desktop/index.rs`、`resolve.rs` | 新增多值索引、更新通知、匹配报告和冲突解释 |
| `dsl/filter.rs`、`dsl/sheets.rs` | 保留旧解码器，增加 v2 词法、类型检查、依赖编译和静态诊断 |
| `core/state.rs`、`runtime/` | 分开管理原始状态、派生属性、关注标记、时间窗口、请求与历史 |
| `providers/`、`main.rs` | 固定回执、可选本地模型、Jev 或通用服务适配器。CLI 负责授权、预算和解释 |

首选复用 Rust 的 [freedesktop-desktop-entry](https://github.com/pop-os/freedesktop-desktop-entry/blob/19765f334a741f1182fa0f8b0da92b7685050b08/src/lib.rs#L276-L397) 解析字段，自行维护多候选索引。可用 [GIO](https://docs.gtk.org/gio-unix/class.DesktopAppInfo.html) 交叉验证。不要直接沿用[首个匹配即返回的查找函数](https://github.com/pop-os/freedesktop-desktop-entry/blob/19765f334a741f1182fa0f8b0da92b7685050b08/src/lib.rs#L31-L61)。目录变化后合并通知，后台生成新索引再原子替换。

### 兼容性与静态检查

[旧扫描器](https://github.com/sonald/wminspect/blob/beba882c03fbb730a41520e7c5bc71ba2a26c590/src/dsl/filter.rs#L934-L973) 会将字符串转小写。v2 以 `version 2;` 开头，只折叠关键字，字符串保留大小写并处理转义。[旧 JSON 和二进制](https://github.com/sonald/wminspect/blob/beba882c03fbb730a41520e7c5bc71ba2a26c590/src/dsl/sheets.rs#L150-L180) 是裸规则列表。新 JSON 加版本对象，二进制加 `WMI2` 文件头。旧格式显式分流，未知版本报错。`sheet verify` 离线检查字段、类型、枚举、循环和动作参数，不调用模型。v2 与 `--no-special` 混用时报告冲突，避免提前过滤。

## 14　分阶段交付与验收

### 第一步　让窗口身份可查，建立无模型基线

先用真实桌面条目和模拟窗口构建匹配测试，再实现 `--explain`。首个可交付功能是按 `app.id`、类别、类型和匹配状态筛选。对相同事件分别运行旧规则和新规则，记录哪些窗口被错误排除。修复 `pin` 的执行与刷新问题，保留旧文件读取能力。

### 第二步　用固定回执跑通整个执行路径

实现 `choose`、未知值、增量调度和历史回放。用可指定顺序、延迟、弃权、断连和错误类型的 MockProvider 覆盖下表。首版只处理受控枚举。`decide`、`score`、复杂事件块和纠正规则在这条路径稳固后分批交付。

| 必测场景 | 可自动断言的结果 |
|---|---|
| `docker-compose.yml`、显式 NORMAL | 保留编辑器，角色分类请求为 0 |
| 同一个应用的两个窗口，只有一个有项目线索 | 应用匹配可共享，项目判断独立。无目标时相关性请求为 0 |
| 两个启动类相同的入口或明确 ID 冲突 | 返回候选与原因。改变文件扫描顺序不改变结果 |
| 拖动、切换目标、模型回执乱序、XID 复用 | 第 11 节用例恰好提交 2 次。过期结果写入实时视图次数为 0 |
| 模型无响应、输入缺失、队列已满 | 观察循环继续。未知取反仍未知。单次查询在截止时间后结束 |
| 历史回放两次 | 相同条件下输出标签、动作序列一致，网络调用和真实动作均为 0 |
| 旧规则与新版规则混合测试 | 旧内置规则回归通过。无效版本、循环、错误类型在执行前失败 |

### 第三步　用真实样本决定哪里值得保留模型

按应用和会话划分开发集与保留集，成对比较旧名称规则、仅用协议与桌面条目、再增加模型三种方案。独立标注应用身份、窗口用途和诊断事件。报告错误隐藏率、误报、漏报、未知占比、覆盖率及各类样本数。同时看每千事件推理次数、队列峰值、事件处理和标签可用的 P95 延迟。

同时在仅离线、本地模型和明确授权的远程模型条件下报告开销。仅对有可复核增益的场景启用模型。如果应用元数据已经解决主要误判，保留无模型路径，把后续试验集中到对话框用途和短暂异常。首版验收不依赖付费服务。

## 15　可复现的桌面条目检查

本节记录设计阶段做过的两项本地检查。测试环境为 Debian 13，使用系统 Python、PyGObject 与 GLib 2.84.4。代码只枚举应用元数据，不启动应用。不同桌面环境的条目数量会不同。

### 检查字段覆盖情况

```python
from gi.repository import Gio

apps = [a for a in Gio.AppInfo.get_all()
        if isinstance(a, Gio.DesktopAppInfo)]
print(len(apps),
      sum(bool(a.get_startup_wm_class()) for a in apps),
      sum(bool(a.get_categories()) for a in apps))
for a in sorted(apps, key=lambda a: a.get_id()):
    print(a.get_id(), a.get_startup_wm_class(), a.get_categories())
```

本次得到 `56 16 53`。有 40 个条目没有启动类。即使知道所有已安装应用，单靠 `StartupWMClass` 也无法覆盖这些条目。另一方面，已知桌面 ID 时即使缺少启动类，仍可读出 Mousepad 的 `TextEditor` 分类。

### 检查覆盖、隐藏和重名

另建两个隔离目录作为 `XDG_DATA_HOME` 与 `XDG_DATA_DIRS`，在其 `applications/` 下放置测试条目，用全新的 Python 进程枚举。条目使用 `Type=Application`、`Name`、`Exec=/bin/true` 与测试中的启动类。下列五项断言全部通过。

| 布置 | GIO 枚举结果 |
|---|---|
| 系统与用户目录都有 `com.example.A.desktop` | 返回用户版本 `User A` |
| 用户的 B 覆盖系统 B，用户版设置 `Hidden=true` | B 从枚举结果中消失 |
| 用户的 C 设置 `NoDisplay=true` | C 仍可读取，标志为真 |
| D 和 E 的 `StartupWMClass` 均为 `Shared` | 两个不同 ID 都保留 |
| 子目录文件 `sub/F.desktop` | ID 为 `sub-F.desktop` |

### 证据边界

这些检查验证了条目发现、字段读取和覆盖规则。第 11 节另用合成事件验证了回执归属。真实窗口与条目的命中率、重挂父窗口时的行为、焦点诊断精度、模型延迟和跨桌面差异仍需实施后测量。建议先在隔离 X11 会话中运行带和不带重挂父窗口的 WM，再用脱敏的真实会话复核。
