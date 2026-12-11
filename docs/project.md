# NextMail 项目开发手册

更新时间：2026-12-11

Nova 与 Lyra 均不在文件夹、收藏夹、联系人入口及设置导航选中项左侧显示标识线，选中状态通过背景和文字颜色表达；设置导航相邻项目无额外间距。

本文是 NextMail 新会话唯一必读的长期技术文档，集中保存当前实现事实、开发细则、工程约定和项目记忆。截止 `2026-08-21-02` 的历史计划保留在 `iterations/`，之后的简短开发记录统一写入按日期倒序排列的 [`iterations.md`](./iterations.md)；重大架构或安全取舍保留在 `adr/`，都只在任务相关时按需查阅。

代码、配置、迁移和测试是最终事实来源。若本文与当前检出内容不一致，先核对实现，再在同一批修改中修正文档。本文不记录某次会话的分支、HEAD、未提交文件或复制粘贴式交接快照。

## 1. 新会话开始方式

接手项目后：

1. 完整阅读本文。
2. 执行 `git status --short` 和 `git log -3 --oneline --decorate`，确认当前 HEAD、远端关系和用户未提交修改。
3. 阅读本次任务涉及的源码、配置、迁移和测试；需要历史范围或设计理由时，再查相应历史 iteration/ADR。
4. 只实施用户明确给出的当前范围，不从“后续设想”中自行选择功能。
5. 不再创建开发计划；完成开发后，在 [`iterations.md`](./iterations.md) 顶部的当天日期区块记录简短的 `- [ ]` 待办项，日期按倒序排列；只有用户明确验收后才改为 `- [x]`。
6. 不得 reset、覆盖、清理或顺手提交用户已有修改；出现重叠时先说明。
7. 按风险完成验证，交付结果和必要的实机验收步骤。

## 2. 产品与当前状态

NextMail 是基于 Tauri 2、React/TypeScript 和 Rust 的本地优先桌面邮件客户端，当前正式版本为 `1.2.1`。

平台边界：

- Windows 10 22H2+ x64 是主要开发与实机验收平台。
- macOS 12+ Intel/Apple Silicon 是正式目标平台；未实际执行的行为不得宣称通过。
- Linux x64 是正式支持平台，提供 DEB、RPM 和 AppImage 安装包；安装时需满足发行版的系统依赖。
- 当前产物没有 Windows 正式代码签名，也没有 Apple Developer 签名或公证。

已经实现：

- 首次启动、可迁移数据目录、账户自动发现和真实 IMAP/SMTP 密码认证。
- 多账户添加、编辑、重新认证、切换、安全移除、独立同步策略和文件夹角色映射。
- SQLite 离线视图、全服务器邮件头与有界文字预览、`BODYSTRUCTURE` 优先同步、按 MIME section 获取完整正文、账户可选正文预取和逐封可见更新。
- 已读、星标、移动、复制、归档、删除的本地乐观更新与持久化 IMAP 待办。
- 在线 IMAP 文件夹创建、重命名、层级移动、删除、全部已读及独立本地排序。
- RFC 2047、RFC 2231 连续附件名（包括先分段后形成完整 encoded-word 的兼容形态）、常见 MIME 字符集、IMAP modified UTF-7。
- Rust 清洗的 HTML/CSS 阅读、远程图片控制、标准 CID、受限 data 图片、误标 octet-stream 图片和 BMP。
- 原始 EML 按需下载、查看与单封另存为，附件元数据先行与 section 按需下载、安全另存为、受控系统打开和所在文件夹定位。
- 当前账户下支持当前文件夹或全部可选文件夹范围的本地搜索；Enter 或搜索按钮显式提交。只匹配主题、收发件人和纯文本正文：3 个及以上 Unicode 字符使用 SQLite FTS5 trigram `MATCH`，通过带连接条件的 `CROSS JOIN` 约束全文索引先于邮件与位置查询，避免 SQLite 3.51 按时间遍历邮件时逐封重复全文匹配；1–2 字符按时间索引从目标范围的新邮件向旧邮件检查并在收满一页后停止，避免先扫描全账户 FTS 虚表；短查询没有匹配或匹配极少时仍可能检查完整目标范围。
- Tiptap/ProseMirror + CodeMirror 富文本写信、源码/预览、带 To/Cc/Bcc 覆盖的模板、签名、变量、回复/转发和内嵌图片。
- 关闭 Composer 时显式决定是否保存；持久化 SMTP 发件、Sent/Drafts APPEND 和 Drafts 定向刷新。
- Windows/macOS 窗口壳、窗口状态记忆、独立设置/账户/定义/预览/原文窗口。
- 设置-通用提供“开机自动启动”开关（默认关闭，Windows 注册表 Run 键 / macOS LaunchAgent，状态只存系统机制）；同一应用标识仅允许一个进程，再次启动时显示并聚焦既有主窗口（含托盘隐藏状态）。
- 中英文、系统/浅色/深色主题、主题色和分层通知偏好。
- 账户隔离的本地联系人、既有邮件后台回填、收信自动沉淀、联系人工作区、最近往来、姓名优先、身份名片/复制/编辑/删除，以及联系人分组管理与 Composer / 模板地址栏整组补全。
- 邮件与联系人列表支持 Ctrl/Cmd、Shift 范围多选及针对当前选择的右键操作。
- NextMail 自有通知窗口、跨平台托盘、可持久化关闭偏好，以及 `v*` tag 触发的三平台 GitHub Release 工作流。
- 基于 Tauri Updater 的签名更新检查与安装；中国大陆优先 NextMail GitHub 反代，其他地区及定位失败优先 GitHub 直连，两种传输地址互为备用。
- 可用更新使用单例独立窗口呈现；Release notes 作为不可信 Markdown 受限渲染，原始 HTML、图片和危险协议不会进入页面。

当前实施状态：

- `1.2.1` 已正式发布并通过用户实机验收：重构多线程多文件夹并发同步引擎、动态自适应 IMAP 会话预算、单写者 SQLite 分组提交与前端流畅逐封流式列表；修复 macOS 原生系统通知点击无法唤起应用及跳转对应邮件的问题（`v1.2.0` 草稿因 macOS 异步权限请求跨 await 持有非 `Send` 对象构建失败，于 `1.2.1` 修复并发布）；确认 Linux x64 正式支持，并接入发布后自动触发官网云端 CI 同步链路。

- `1.1.1` 已正式发布并通过用户实机验收：支持点击系统新邮件通知恢复主窗口并定位邮件，汇总通知定位该批最后一封；对齐 Tauri 依赖以修复开发启动版本不匹配。系统通知的平台限制见下文。

- `1.1.0` 已通过用户验收：新增系统通知与公共域名/MX 邮箱识别，修复多处 UI、主题适配及模板/签名编辑器初始化问题。

- 富文本工具栏等 Tiptap `create` 生命周期完成后才订阅光标样式；编辑器卸载或销毁时移除工具栏，避免添加模板/签名等窗口首次渲染时读取未挂载视图的 `domAtPos` 而触发整窗错误兜底。工具栏回归覆盖无视图创建、挂载及卸载，定义编辑器集成测试使用真实富文本组件。

- 设置 → 通知新增“使用系统通知”（默认关闭）及多邮件处理选项（默认数量汇总，可改为最后一封摘要）；启用后隐藏自有窗口的堆叠/替换、条数及显示时长，账户/文件夹筛选保持有效。一轮账户同步完成后发送一条系统通知，汇总以去重、筛选后的完整候选数量计算，不受自有窗口显示条数限制；单封始终显示发件人与主题，摘要不下载正文。初次同步、总开关和演示模式继续抑制通知。官方 `tauri-plugin-notification` 仅 Rust 调用，不增加前端通知权限；首次启用请求插件权限，发送失败进入现有脱敏日志。点击系统通知通过插件 `on_action` 与自有通知共用导航：恢复主窗口、定位对应账户/文件夹和邮件，并按原通知行为标为已读；数量汇总定位该批最后一封。邮件或文件夹已不存在时使用原有文件夹回退，账户移除后忽略。回调仅携带随机令牌，由 Rust 内存中最多 128 条、24 小时有效的一次性映射解析公开位置 ID，不接受回调传入的账户/邮件 ID；切换通知偏好、移除账户或退出进程会使相关映射失效。桌面插件权限返回不能证明用户操作系统未屏蔽，通知时长、声音、勿扰及历史由系统控制；Windows 插件当前仅支持屏幕上横幅的点击，移入通知中心后无法回报点击，也不支持应用退出后的冷启动定位。macOS/Linux 的点击行为仍取决于系统通知服务。
- 账户管理列表移除 viewport 内边距，使项目左缘与上方标题对齐，滚动条继续位于列表内容外侧。

- 所有账户、邮件发件人与联系人头像共用 `IdentityAvatar`，默认使用主题圆角（Nova 为适度圆角，Lyra 为直角），业务入口不再单独覆盖圆角。

- 账户管理列表去除装饰边框、项目间隙及左侧选中线，复用 Nova/Lyra 圆角；列表和详情滚动容器向右扩展 12px，通过等量 content 内边距保持内容位置，使滑块位于内容外侧。初始化向导收窄侧栏并减少正文留白，为账户表单提供更多横向空间。
- 邮件服务器识别顺序为：已知公共邮箱域名直接匹配 → 企业自有域名查询 MX（最多 3 秒）并匹配内置服务商 → 既有 SRV/autoconfig 回退 → 手动填写。配置集中在 `src-tauri/src/adapters/mail_providers.rs`，覆盖 QQ/Foxmail、网易个人与企业、阿里、Google、Microsoft、iCloud、Yahoo/AOL、Fastmail、Zoho 和 Yandex/GMX 等常用服务商。MX 只读取最低优先级值的一组主记录，使用域名边界及最长后缀匹配，未知/冲突记录不猜测；识别不发送凭据，全部内置端点为 TLS 或 STARTTLS。MX 是服务商线索而非登录能力保证，网关转发、地区和租户差异可手动调整；当前未增加 OAuth，要求 OAuth 的服务仍不能仅靠密码登录。

- `1.0.1` 已通过用户验收：新增默认 Nova 与可视化风格切换，保留 Lyra；支持邮件拖入文件夹，优化文件夹拖动排序及列表选中样式。

- 隐藏演示模式已通过用户实机验收：设置 → 关于 → 应用信息的 NextMail 标题连续点击 11 次后确认进入（相邻点击不超过 2 秒，点击其他位置重置）。进入前需关闭写信、模板与签名编辑窗口，防止丢失未保存内容；确认后关闭其他业务窗口并重载主窗口，清除真实 Query 缓存、选择与回调。演示账户、联系人及 12 封不同类型邮件均为双语虚构商务内容，展示身份统一使用 `next-mail.app` 域名；已读、星标、搜索、移动/复制/归档/删除及文件夹收藏等只操作内存。账户管理、文件访问、真实设置与独立邮件窗口在演示期间不可用；新建邮件按钮保持正常外观，点击时静默忽略。
- 演示状态和语言偏好仅保存在 Rust 进程内，WebView 启动先读取状态再挂载业务 UI；`api.ts` 经演示适配层读取内存数据，Rust Command 入口另以允许列表阻止访问真实业务。演示 HTML 仍经现有 Rust 权威清洗器与原有 sandbox iframe。进入时停止后续收发调度、屏蔽真实邮件事件与通知；已经开始的真实网络操作允许完成收尾，不中途取消已提交 SMTP 发送。Ctrl+L（macOS 同时支持 Cmd+L）呼出语言选择框，并切换界面与演示文案；原生菜单 accelerator 覆盖 iframe 焦点，未放宽邮件脚本权限。只能完全退出进程并重新打开恢复正常，关闭到托盘或重新聚焦不会退出演示。

- `1.0.0` 正式版已通过用户验收：重新设计写信编辑器与整体界面，支持已发送邮件再次编辑，改善服务器草稿内容保真，并修复超过两个字符的邮件搜索长时间等待。
- `0.9.0` 已完成并发布：同步新邮件时批量取得有界纯文本预览，没有纯文本时使用稳定占位符，完整正文与附件继续按需下载；前端完成资源与调用入口拆分、默认跟随系统主题，并统一图标主题色和标题栏外观。
- `0.8.7` 已完成并通过验收：新增进程级隐藏演示模式与演示语言切换；IMAP 完整同步扩展为三条动态工作会话和一条交互会话，健康连接可短时复用；非标准 `BODYSTRUCTURE` 自动降级恢复；邮件列表使用虚拟化并移除待同步云端图标。
- `0.8.6` 已完成并通过验收：联系人页新增账户内分组管理，支持创建、改名、搜索选择成员与删除；Composer 和模板的 To/Cc/Bcc 地址补全支持整组加入并去重。
- `0.8.5` 已完成并通过验收：HTML 正文滚动条移入右侧留白并使用常显主题滑块；文件夹与邮件列表滑块在留白内居中，分栏拖拽命中区收窄并与滚动条操作区分离。
- `0.8.4` 已完成并通过验收：邮件正文中的超宽图片按阅读视口等比例缩小；邮件列表右键菜单和邮件详情右上角更多菜单支持将单封原始邮件另存为 EML。
- `0.8.3` 已完成并通过验收：Composer 富文本编辑、HTML 预览与实际发件正文复用统一样式，默认保持紧凑的 `14px / 1.2` 排版，显式格式继续覆盖默认值，旧草稿发件时自动补齐统一样式且引用原文保持独立。
- `0.8.2` 已完成并通过验收：从邮件中编辑联系人时保持当前邮件详情；正文尚未收取完成时不再提前展示可能被正文引用的图片附件，正文与 CID 判定完成后再显示最终附件。
- `0.8.1` 已完成并通过验收：支持识别并展示发送方标记的高优先级邮件；本地搜索收敛到主题、收发件人和正文，支持当前文件夹与当前账户全局范围切换，并改善大型文件夹中的短字符搜索；从邮件地址编辑联系人时直接弹出编辑器，不再切换联系人页面或等待往来邮件载入。
- `0.8.0` 已完成并通过实机验收：侧栏新增可持久化的真实文件夹收藏，以及固定的星标邮件、未读邮件聚合入口；邮件列表支持直接切换已读状态，未读聚合视图会把本次打开后已读的邮件保留到离开视图；文件夹与邮件列表支持方向键选择，并按账户恢复最后选中的文件夹；同步提示、滚动条、文件夹点击区域与对齐得到收敛；修复 HTML-only 邮件混入文档标题、重复点击当前文件夹清空阅读状态的问题，并改善新附件大小估算。
- `0.7.1` 已完成并通过 Windows 实机验收：新写邮件自动插入的默认签名与正文之间补上细分隔线；模板插入不再套用编辑器盒样式、按原样呈现；Composer 默认行距得到收紧；未下载附件在大小右侧显示云朵标记，另存为改为先选择保存位置再下载（取消不产生下载），转圈只在附件内容实际传输时出现。
- `0.7.0` 已完成并通过 Windows 实机验收：数据库基线重置为单一迁移 `0001_bootstrap.sql`，不再支持从旧版本升级（旧库校验失败，需重建数据目录）；新增开机自启开关、Windows 单实例聚焦、网易系邮箱 IMAP ID 身份标识；初次同步先建完整文件夹树再逐文件夹同步；修复复选框整行交互范围与初始化向导标题栏遮挡。
- `0.6.7` 已完成并通过 Windows 实机验收：启动时幂等修复 v0.6.5 及更早 Windows 构建写入的 CRLF 迁移校验和，老库可正常升级；头部与 `BODYSTRUCTURE` 拆分为两条 FETCH，QQ 退信邮件的 NIL 编码结构解析失败时按批降级跳过，不再中断整账户同步。
- `0.6.6` 已完成并通过 Windows 实机验收：同步进度与邮件到达事件 100ms 合并写入，进度订阅收敛到 memo 化侧栏，主要面板全部 memo 化并稳定回调，修复大量邮件同步时拖拽分隔条卡顿；新增 `.gitattributes` 固定迁移 SQL 为 LF，消除 CRLF 检出导致 sqlx 迁移校验和不一致、不同机构建互相打不开数据库的问题。
- `0.6.5` 已完成并通过 Windows 实机验收：邮件头改为 20 UID 流式批取，单账户 IMAP 会话预算调整为两条同步加一条动态交互连接，待办使用独立循环；修复同步进度查询风暴与 OOM、SQLite 写竞争中断同步、正文引用的误标 CID 图片及 `BODYSTRUCTURE` 分段附件名解析。
- `0.6.0` 已完成并通过实机验收：长浮层受视界约束，Composer 支持文件拖入附件和签名分隔，邮件与联系人可取消单选；补齐 macOS Dock 恢复、通知从属禁用、文件夹排序反馈与 WebView 原生右键菜单策略，并修复草稿附件无法删除的问题。
- `0.5.0` 已完成并通过 Windows 实机验收：邮件头同步保存 `BODYSTRUCTURE`，正文、CID 资源和普通附件按 MIME section 选择性获取；附件区改为按需下载的紧凑文件块与右键菜单，并修复文件夹操作对话框的交互锁和浮层遮挡问题。
- `0.4.1` 已完成并通过 Windows 实机验收：同步正文回填容忍服务器端已消失邮件，单账户 IMAP 会话预算扩充为 6；浅色邮件表面与身份头像视觉统一，并修复 Windows 退出时的 Chromium WebView 窗口类清理错误。
- `0.4.0` 已完成并通过 Windows 实机验收：统一重构桌面表面层级、标题栏边界、信息密度、中性灰阶深色基调及键盘焦点态；邮件深色模式在不放宽 opaque sandbox 的前提下，增加作者原生深色识别、安全 CSS cascade、HSL 明度转换和文字/背景/边框对比度校正。
- `0.3.1` 已完成 Composer 地址栏、联系人候选键盘操作、富文本 Tab、邮件标题与按钮 hover 优化，并为回复/转发提供同一行的明确原文标题；本轮已通过自动验证和用户手动验收。
- `0.3.0` 已完成独立安全更新窗口、全局对话框层级修正、设置选择项交互优化、分段 MIME 附件名兼容与新应用图标；四平台 Release workflow、自行生成的直连/大陆代理 updater 清单及公开发布链已经实际运行并验收通过。

最近完成并通过 Windows 实机验收的计划为 [`2026-08-16-01-composer-signature-divider-and-plain-template`](./iterations/2026-08-16-01-composer-signature-divider-and-plain-template.md) 与 [`2026-08-16-02-attachment-cloud-badge`](./iterations/2026-08-16-02-attachment-cloud-badge.md)；此前的 [`2026-08-14-04-imap-streaming-sync-and-inline-parts`](./iterations/2026-08-14-04-imap-streaming-sync-and-inline-parts.md)、[`2026-08-14-03-desktop-interaction-fixes`](./iterations/2026-08-14-03-desktop-interaction-fixes.md)、[`2026-08-14-01-imap-selective-content-and-attachments`](./iterations/2026-08-14-01-imap-selective-content-and-attachments.md) 和 [`2026-08-14-02-folder-dialog-layering`](./iterations/2026-08-14-02-folder-dialog-layering.md) 均已验收。开发计划文档最终停留在 [`2026-08-21-02-unread-view-and-sync-feedback`](./iterations/2026-08-21-02-unread-view-and-sync-feedback.md)，后续只维护按日开发记录。

仍未排期：

- IMAP IDLE、无 IDLE 轮询和秒级失败重试。
- 会话聚合、跨账户搜索、统一收件箱。
- 跨机账户重绑定。
- 正式代码签名与公证。
- 规则、日历、PGP/S-MIME、EML/MBOX 导入与批量导出和 Linux 深度适配。

这些只是长期记忆，不是自动生效的路线图。下一次开发以用户当前计划为准。

## 3. 技术栈与仓库地图

前端使用 React 19、TypeScript 5.9、Vite 7、TanStack Query 5、react-i18next、react-markdown 10、Tailwind CSS 4、Radix Primitives、Tiptap/ProseMirror 3.35、CodeMirror 6、Vitest、Testing Library 和 jsdom。

文件夹排序与邮件移动共用 `@dnd-kit/core` 拖拽上下文：文件夹长按 360ms 后可同级排序，子树整体移动，保持单条插入线；邮件移动超过 6px 开始拖动，支持单封与已选多封，按实际来源文件夹分组复用既有移动 Command。真实文件夹与收藏入口均可接收邮件，虚拟星标/未读、不可选文件夹和全部来自目标文件夹的选择不接受投放；待操作邮件不能开始拖动。Escape 或释放到目标外取消，切换账户或工作区卸载上下文。多来源部分失败时等待所有分组结束再刷新缓存，并移除已成功移动的选择；错误沿用列表提示。拖拽不载入正文，边缘自动滚动限定在文件夹列表；现有方向键选择及右键操作继续保留。

拖拽源按包含 CSS 位移的实际可见矩形测量，避免虚拟邮件行的预览偏移；紧凑预览跟随鼠标右下方，文件夹预览使用 50% 透明度，便于看清目标名称。文件夹排序期间关闭列表内容的指针命中以抑制普通行 hover，dnd-kit 仍按矩形检测排序目标并显示插入线；结束或取消后恢复，邮件拖入目标的高亮不受影响。

桌面/Rust 使用 Tauri 2、Tauri Updater、Tokio、async-imap 0.11、lettre 0.11、mail-parser 0.11、mail-builder 0.4、SQLx 0.9、SQLite WAL/FTS5、rustls 0.23、keyring 4.1、Ammonia 4、cssparser 0.37 和 fontdb 0.23。精确版本以 lockfile 和 manifest 为准。

```text
src/
  app/                  IPC 门面、DTO、Query key、外观、语言、平台入口
  app/api/              按账户、邮件、联系人、写信、偏好和生命周期拆分的 IPC 实现
  components/ui/        自有基础组件与滚动容器
  components/window/    跨平台标题栏
  features/             accounts/composer/contacts/mail/notifications/onboarding/preferences
  locales/              zh-CN、en-US；每种语言按业务域拆分并由 index.ts 聚合
  styles/               语义主题与全局样式
src-tauri/
  capabilities/         各窗口最小权限
  migrations/           只增不改的 SQLx 迁移，当前到 0034
  src/core/             无 Tauri/SQLx/协议库依赖的 DTO、错误与 ports
  src/application/      账户生命周期与纯业务组合用例
  src/adapters/         JSON、Keyring、发现、连接测试和系统集成
  src/protocols/        IMAP/SMTP/MIME/HTML/TLS Adapter
  src/storage/          SQLite 与内容存储的窄 Repository
  src/commands/         薄 Tauri Command
  src/state.rs          唯一组合根
  src/mail_runtime.rs   账户 Supervisor 门面
  src/composer_runtime.rs
  src/notification_runtime.rs
app-icon.png                README 展示与 Tauri 各平台图标的唯一源图
testdata/mail-rendering/ 正式邮件保真与恶意内容回归语料
docs/project.md          本文
docs/iterations/         截止 2026-08-21-02 的历史开发计划
docs/iterations.md       按日期倒序排列的简短开发记录
docs/adr/                按需查阅的长期架构决策
```

仓库只有 `src-tauri/Cargo.toml` 一个 Rust package。根目录不得出现 Cargo Workspace、根 `Cargo.toml`、根 `Cargo.lock`、根 `target` 或业务子 crate。

## 4. 不可破坏的架构边界

### 前端与 IPC

- 外观偏好新增 `style: "nova" | "lyra"`，与 `theme` 明暗模式独立；Rust 读取旧配置时为缺失字段补 Nova，未知枚举值拒绝。设置中的双预览卡共享实际圆角与控件高度令牌，随明暗模式和主题色变化，使用原有偏好保存、乐观回滚与跨窗口事件链路。窗口按钮、身份头像及列表无间隙等既有几何约定不变。

- React 不直接访问 SQLite、邮件服务器、任意文件系统或系统凭据库。
- 业务组件统一通过 `src/app/api.ts` 和稳定 DTO 调用 Command，不散落裸 `invoke`；`api.ts` 只保留稳定公共门面，具体调用按业务域放在 `src/app/api/`。
- `src/app/types.ts` 与 Rust DTO 维持 camelCase 序列化契约。
- TanStack Query 管理读取模型；Event 只携带公开 ID、状态、进度或修订并触发精确失效/重读，不推正文。
- Query key 使用集中工厂；邮件详情稳定为 `['message', accountId, mailboxId, messageId]`。
- 外观偏好由各 WebView 的 TanStack Query 管理，窗口间通过 Rust 持久化值和窄事件同步。
- 中英文资源分别按通用、初始化、邮件、联系人、写信、账户、设置和错误域拆分，数量较多的错误文案继续按账户、邮件、写信、联系人和系统分类；同一语言的 `index.ts` 聚合为既有翻译 key，业务组件无需感知文件边界。测试会忽略语言特有复数后缀后校验两种语言的 key 集合。

### Rust 分层

- `core` 不依赖 Tauri、SQLx、`tracing` 或具体协议库。
- `application` 组织账户生命周期、回复/转发、定义变量等纯业务用例。
- `adapters`/`protocols` 隔离系统和第三方类型；`storage` 提供窄 Repository。
- `state.rs` 是组合根，具体配置、凭据、协议、Repository、系统 opener 和通知通过 ports 注入。
- Command 保持薄，只做 DTO 接收、用例委托、稳定错误转换和窄事件发布。
- `commands` 按系统、账户、窗口、邮件和 Composer 领域拆分，`mod.rs` 只保留共享事件载荷与稳定公开 re-export；Command 名称和 IPC 注册路径不随文件拆分变化。
- `storage/repository.rs` 只保留 Repository 组合与正文写入，数据库生命周期、邮件读取和公共存储辅助代码分别位于 `database.rs`、`message_read_repository.rs` 与 `support.rs`。
- 大型单元测试放在所属模块旁的 `模块名/tests.rs` 中，并继续作为 `#[cfg(test)]` 子模块编译，以保留对模块私有实现的测试能力。
- 公开失败统一为 `CommandError { code, params, retryable }`；UI 不得得到密码、Token、服务器原始响应、内部路径或堆栈。
- 基础设施错误统一通过 `diagnostics::command_error`（共享转换器保留调用位置）生成安全诊断：仅记录稳定错误码、错误类型、原因分类、OS/SQLite 数字错误码和 Rust 来源位置。权限不足、文件占用、磁盘满、数据库繁忙、连接/协议/凭据等原因以允许列表中的 `params.reason` 供 UI 翻译；业务校验继续使用稳定错误码。`CommandError` 的 Debug 不含 params，日志 observer 也不接收 params。
- `api.ts` 统一规范化和记录失败；所有错误展示使用 `formatCommandError`，保留安全原因并显示可供排查的稳定错误码，中英文错误码覆盖由源码扫描测试保护。后台记忆文件夹位置的连续同类失败只提示一次，成功保存后解除抑制；主动操作的错误仍在原表单或页面提示。读取仅对 `retryable` 错误重试一次且不因窗口重新聚焦而自动重取，写操作不自动重试。

### 窗口与 Capability

窗口包括 `main`、`composer-*`、`settings`、`accounts`、`definition-*`、`message-preview-*`、`raw-message`、`notification-*`、`update`。

- 每类使用独立最小 Capability；前端没有 Shell、数据库、任意网络、任意文件或任意建窗权限。
- `settings`、`accounts`、`raw-message`、`update` 是单例；动态窗口按稳定业务目标复用。
- 普通窗口先隐藏，React 懒加载和首批 Query 完成后显示；错误边界也要显示。
- 窗口状态由 Rust 侧 `window-state` 保存；动态标签映射为公共类别，通知窗口不保存。
- Windows 使用 React 自绘控制；macOS 使用 Overlay 和原生交通灯。
- 业务窗口标题随语言变化；主窗口和通知保留 `NextMail`。
- 系统托盘由 Rust 创建并按界面语言更新菜单；Windows/macOS 左键显示主窗口，右键提供显示、设置、退出。Linux 受 Tauri/AppIndicator 限制不产生托盘点击事件，左键显示菜单并通过“显示主界面”恢复窗口。
- 主窗口关闭请求由 Rust 统一拦截。默认询问最小化到托盘或退出；关闭询问后由设备级偏好直接隐藏或退出。托盘不可用时不得隐藏成无法恢复的窗口，托盘菜单“退出”作为明确动作不二次询问。
- 应用按标识符保持单实例：再次启动时第二个进程退出，第一个进程显示、还原并聚焦主窗口；开发构建与安装版共用同一标识，两者同时运行受同一约束。
- macOS 在没有可见窗口时响应 Dock 的 reopen 事件，重新显示、还原并聚焦既有主窗口。
- App 明确退出统一先销毁全部 WebView 窗口，再调用 Tauri `app.exit(0)`，避免 Windows Chromium/WebView2 在进程退出时残留窗口类清理错误；不得用 `std::process::exit` 绕过 Tauri 的退出事件与插件清理。

## 5. 数据、同步与协议记忆

### 数据与配置

```text
.nextmail-data.json
content.sqlite
raw/<hash-prefix>/<hash>
attachments/<hash-prefix>/<hash>
cache/attachment-open/...
```

设备级托盘、关闭与更新偏好保存在系统应用配置区的 `config/desktop-preferences.json`，不随邮件数据目录迁移。每个账户最后选中的真实或虚拟文件夹随账户记录保存在 `config/accounts.json`；启动或切回账户时恢复该文件夹，记录无效时依次回退到真实收件箱和第一个可选真实文件夹。

- SQLite schema metadata 当前为版本 34：自 2026-08-15 起以 `0001_bootstrap.sql` 作为数据格式 29 的完整基线，不再支持从 0.6.x 及更早版本数据库升级，旧库打开按 `data_directory.database_migration_failed` 失败，需重建数据目录；后续迁移继续只增不改，`0030_mailbox_favorites.sql` 增加账号隔离的真实文件夹收藏状态，`0031_message_priority.sql` 保存从常见邮件优先级头部归一出的高优先级标记，`0032_global_message_search.sql` 为跨文件夹结果定位增加消息到文件夹的时间索引，`0033_contact_groups.sql` 增加账户内联系人分组与成员关系，`0034_account_imap_session_ceiling.sql` 持久化各账户学到的自适应 IMAP 会话天花板。migration 编号是本地数据格式序号，不等于产品阶段编号。
- `.nextmail-data.json` 的 `format_version` 当前为独立版本 1，不是 SQLite schema 版本。
- 已发布迁移只允许新增，不得修改。
- 迁移 SQL 行尾由根目录 `.gitattributes` 固定为 LF：sqlx 校验和按编译时文件原始字节计算，行尾漂移会使不同机构建的二进制互相打不开对方迁移过的数据库。
- 所有账户业务数据按匿名 `account_slot_id` 隔离。
- 多表可见状态使用 SQLx 事务；写事务统一用 `BEGIN IMMEDIATE` 在入口取得 SQLite 单写者槽并受 15 秒 busy timeout 约束，避免读后升级写锁时直接 `SQLITE_BUSY`；网络、MIME 和慢文件 I/O 不持有 SQLite 写锁。
- 内部路径和内容哈希不返回 React。
- 账户配置、本机偏好和窗口状态在系统应用配置区；密码及未来 Token 只进入服务名 `com.taurusxin.nextmail` 的系统凭据库。

### 联系人投影

- `contacts`、`message_contacts`、`contact_backfill_state` 全部按匿名 `account_slot_id` 隔离；邮箱规范化只清理首尾空白并折叠 ASCII 大小写，不做服务商别名合并。
- IMAP 解析收集 `From`、`Sender`、`Reply-To`、`To`、`Cc`、`Bcc`，与邮件投影在同一短事务内幂等写入；首次自动创建优先采用有效的邮件头显示名，没有有效显示名时才取邮箱前缀。邮箱一旦匹配本地联系人，后续邮件头不得改写其姓名。
- 既有邮件后台回填使用稳定 message rowid 游标，每批 200 封，只能从已持久化的 `From`、`To`、`Cc` 恢复；回填状态可中断续跑，变化事件按批次合并。
- 联系人邮箱是不可变身份键；允许新增、改名和账户内直接删除。删除会级联移除本地邮件关联，后续同步再次发现同邮箱时允许按现有自动命名规则重新创建。
- 邮件持久化头部名称保持原样；读取时批量生成 `AddressPresentation`，展示优先级为当前账户联系人姓名、邮件头/草稿名称、邮箱。禁止 React 逐行查询或跨账户借用身份。
- `contact_groups` 与 `contact_group_members` 保存账户内分组及多对多成员关系，复合外键阻止跨账户引用。分组名称清理首尾空白，最多 80 字符且不含控制字符，账户内按 Unicode 小写形式唯一；允许空组。保存以短写事务整体替换成员并检查 revision，错误成员或过期修改全部回滚；删除联系人级联移除其分组关系，删除分组保留联系人。
- 联系人页加号右侧提供分组管理按钮；独立对话框左侧为名称/人数列表，右侧可编辑名称、搜索和分页勾选成员、仅看已选，搜索或翻页不丢已选成员。保存/取消明确结束编辑，离开未保存编辑时提示放弃，删除分组需在对话框内确认。
- `list_contact_suggestions` 返回 `{ contacts, groups }`，非空搜索最多包含 20 位联系人（地址栏请求 8 位）及 4 个名称匹配的非空分组；分组候选携带同一快照内的 revision 和完整成员。共享 `RecipientField` 在 Composer 和模板的 To/Cc/Bcc 中显示分组人数，鼠标或方向键加 Enter 选中后一次展开为普通地址标签，并在当前栏内按邮箱去重；支持含空格的名称搜索及 Escape 收起候选，发送/保存仍使用普通地址 DTO。
- 联系人和分组变更共用 `contacts-changed { accountId, revision }`，只触发账户范围的联系人、分组、邮件列表、详情、Composer 和模板地址查询失效，不携带联系人或邮件内容。

### 同步模型

完整账户同步只有四类入口：首次设定账户、应用启动、账户配置的 1/5/10 分钟周期、用户手动收取；`0` 表示仅手动。设置变化只重置计时。持久化待办、Sent/Drafts APPEND 和 Drafts 定向刷新不触发完整同步。

同步遍历全部可选文件夹：先用 `ensure_mailbox` 建齐完整目录树，再对已同步过的文件夹执行 `STATUS (UIDVALIDITY UIDNEXT MESSAGES UNSEEN [HIGHESTMODSEQ])` 快速筛查，元数据完全一致（且开启全文同步时无缺失正文）的文件夹直接跳过。待同步文件夹进入统一的账户级优先级任务队列（`FolderOpen` → `HeaderBatch` → `Reconcile` → 可选 `BodyFetch`），按“当前聚焦文件夹（经 `set_sync_focus` 动态感知，含未读/星标聚合视图）> 收件箱 > 已发送/草稿 > 其他文件夹”调度，空闲 worker 优先保持已 `SELECT` 文件夹亲和并在多文件夹间并发推进。文件夹内待抓 UID 按**降序**分批并采用 `5 → 10 → 20` 慢启动批大小，使最新邮件率先入库并自上而下流入列表。每批在内存中完成头部解析、批量 `BODYSTRUCTURE` 分析及最多 8 KiB 的纯文本预览抓取后，通过 `storage` 层的单写者 `SyncWriteActor`（按窗口合并为短 `BEGIN IMMEDIATE` 分组提交事务，单个请求以 `SAVEPOINT` 隔离）**一次性写库**；遇到非标准 `BODYSTRUCTURE` 污染响应流时仅丢弃该受污染会话并在当前进程内将该账户平滑降级，其余 worker 在下一批次边界无缝切换而不中断整轮同步。支持 `CONDSTORE` 且无远端删除时，对账优先使用 `CHANGEDSINCE` 增量拉取标志变更，仅在实际修改本地行时才触发 `mailbox-reconciled` 列表刷新；同步期文件夹元数据更新只刷新侧栏计数。已提交的新邮件经按账户 32ms/32 封聚合器仅向 `main` 窗口定向发送 `messages-arrived`（只对当前聚焦真实文件夹或未读/星标视图携带列表摘要，后台文件夹仅传脏标记）。前端按帧自适应步进（队列小时 1 封/帧、积压时逐步提速至 8 封/帧）通过二分查找跨页有序插入 TanStack 无限查询缓存，不再裁剪首页 50 封导致翻页丢邮件，溢出时仅局部刷新首页；`MessageListPane` 对派生列表与索引表做 `useMemo`、行组件 `memo` 化并提升单一列表级 `ContextMenu`，`useListSelection` 去除每帧全量 `join`，避免列表增长后逐帧卡顿。`SyncProgress` 新增 `activeMailboxNames` 展示并发活跃文件夹。

默认同步邮件头、有界文字预览和 `BODYSTRUCTURE`，在同一落库事务保存附件文件名、类型、大小和稳定 IMAP section，不下载附件内容。`BODYSTRUCTURE` 对 `BASE64` part 报告 MIME 编码正文大小，首次落库按 `encoded × 19 / 26`（约 `× 0.730769`，整数四舍五入）估算原附件大小；非 BASE64 编码保持服务器大小。附件实际获取后由内容字节数覆盖为真实大小，历史未下载附件不迁移。`BODYSTRUCTURE` 的附件 `filename`/`name` 参数复用完整 MIME 解析器处理 RFC 2047 与 RFC 2231 扩展、分段形式。打开缺失正文时优先从本地原始 EML 重建，否则读取 `BODYSTRUCTURE` 并只获取选中的纯文本/HTML section；HTML 根据实际 CID 引用补取对应 Content-ID part，包括被服务器误标为 `application/octet-stream` 的候选，下载后仍须通过既有图片类型、文件魔数和大小预算才会内联并从附件列表移除，其余附件保持未下载。正文可用前，阅读区不展示尚未完成 CID 内联判定的附件投影；正文加载完成后才显示最终附件。加载期间正文区域只显示 spinner，失败后再显示错误与重试。启用“自动下载邮件正文”后，正文回填作为低优先级任务在头部与对账完成后并发执行；正文回填不产生新邮件候选，Drafts 定向刷新跳过正文阶段。正文回填对服务器已消失的单封邮件跳过而非失败整条同步，本地 stub 由随后的 reconcile 修剪。`BODYSTRUCTURE` 缺失、结构无法可靠映射或当前账户已触发结构兼容降级时回退既有完整 `BODY.PEEK[]` 路径；普通网络失败不静默扩大下载范围。

HTML-only 邮件的派生纯文本与列表预览只从 `<body>` 内容提取，不包含完整 HTML 文档 `<head>` 中的 `<title>`；完整原始邮件与按 MIME section 获取正文使用同一规则。真实 `text/plain` 部分仍保持优先。

邮件正文中的 `<img>` 最大宽度由阅读器限制为 iframe 视口扣除正文留白后的宽度（含图片边框），超宽图片保持比例缩小，图片点击行为不由阅读器改写。HTML 正文左右各保留 16px 总留白，分为外层 8px 与 iframe 内 8px；正文宽度独立于滚动条计算，6px 滑块位于右侧原有留白内，不因有无溢出改变正文宽度。为保持无 scripts / same-origin 的隔离，正文通过注入受控 CSS 定制 iframe 自身滚动条，颜色复用宿主 `--muted-foreground`，有溢出时始终显示、悬停加深，不自动隐藏。

未下载附件的单击打开、右键打开、打开文件夹和另存为都只获取该附件对应的 MIME section，再复用账户所有权校验、危险扩展名处理和内容寻址缓存；既有本地原始 EML 仍优先用于离线提取。section 只接受规范化数字点路径，禁止把未验证字符串拼入 IMAP FETCH 查询。

全局跨账户共享最多 24 条 IMAP 会话，不再把并发同步限制为 2 个账户。每账户采用自适应会话预算（`2..8`，硬上限 `12`，叠加内置服务商保守提示与 `0034` 持久化的安全天花板）：无记录时从 `3` 起步，队列有积压且连续健康时按 2 秒间隔慢启动 `+1`；遇到登录/抓取限流（`[LIMIT]`、`too many connections` 等）或连接重置时按 `×0.75` 收缩并持久化新天花板、进入 60 秒冷却并将失败批次退回队列重试，不误判为认证失效也不中断整轮同步。每账户始终为按需正文、附件和持久化待办预留至少 1 条交互会话，当多个交互请求并发排队时同步 worker 在批次边界主动释放连接让位。同步结束后保留的健康会话最多缓存 120 秒，下次同步前逐条经 `NOOP` 验证复用，仅丢弃失效会话而不作废整池。

登录后若服务器声明 `ID` 能力（RFC 2971），发送 `name=NextMail`、`version=<Cargo 包版本>`、`vendor=NextMail` 的身份标识；网易系邮箱（163/126/188）对未标识客户端拒绝邮箱操作（`Unsafe Login`）。ID 发送失败不中断连接，仅记警告。

已读、星标、移动、复制、归档和删除支持单封或同账户同文件夹批量 ID，在同一事务更新本地投影并写入 `pending_operations`。持久化待办使用独立于完整同步的账户运行循环有序重放，同步大量邮件时仍可使用第四条交互会话；邮件列表不为该后台状态显示云端同步图标，异常退出仍可恢复。缺少 UIDPLUS 时不得执行宽泛 EXPUNGE。

文件夹结构变更和全部已读必须在线成功后再事务更新本地投影。结构操作使用账户级 mailbox 路径写锁，普通同步/正文/待办/APPEND 使用读锁；锁不跨 SQLite。文件夹本地排序不改变服务器路径。

大规模同步的前端缓存边界：虚拟列表的取键回调随邮件 ID 集合变化，固定 50 封的首页轮换也会重算测量；每次列表变化清除已移出列表的尺寸记录并解除失效 DOM 观察，测量缓存随当前已加载列表规模而非历史同步量增长。正文变化只失效对应 account/message 的详情查询，不重取整个账户；正文和 EML 查询失去订阅后立即回收，已完成 Mutation 失去订阅后也立即回收，避免长时间保留正文、草稿和密码变量。后台文件夹到达队列只保留脏标记，首页溢出重读复用已有请求，卸载时清理队列并停止后续刷新。Rust 的进度快照仍逐封更新，跨 WebView 发送在同阶段/文件夹内最多每 100ms 一次，阶段切换与错误立即发送；前端缓存合并同时拒绝缓冲区内的迟到 revision。逐封落库及邮件到达事件不变。

以上边界由 2 万次首页轮换、1 万次到达突发、详情精准失效与缓存回收回归测试覆盖；Windows WebView 工作集的长期走势仍须使用真实大型邮箱实机验收，自动测试不等于进程内存实测。

### 草稿与发件

- 草稿保存 Tiptap JSON、HTML、纯文本和 revision；停止输入不会自动保存。
- Composer 的富文本编辑、HTML 预览和发件正文复用同一份安全内容样式，默认字号与行距为 `14px / 1.2`；该样式随 HTML 正文持久化和发送，显式字号、颜色、模板及签名样式继续覆盖默认值，引用原文保持独立样式范围。
- 富文本工具栏按撤销/重做、字体/字号、文字格式/颜色、列表/引用、链接/图片/HTML 分组直接展示，窄窗口自动换行。工具状态随光标、选区和撤销同步，混合格式单独表示；继承的可编辑内容样式也参与回显，快捷键与按钮共用格式逻辑。
- 字体面板支持搜索已安装字体并以该字体展示预览；Rust 通过注入的 SystemFontProvider 在阻塞任务中首次扫描系统字体目录，只缓存去重后的名称（最多 4096 项），不向前端暴露字体文件或路径，不复制/分发字体。前端列表最多展示 100 个匹配项，可继续搜索缩小范围；读取失败在面板内提供原因和重试。字体安装变动在重启后生效，收件端的实际字体仍由其安装情况决定。
- 字号提供常用选项并允许输入 6–144 的小数，支持 px/pt、默认 px；文字色与背景色使用连续色彩面板，支持色相/饱和度/明度与 HEX/RGB 输入，应用时保留原选区。
- 空白富文本编辑面通过完整 flex 高度链撑满滚动容器。禁用自动尾段补回；空行退格同时清理仅承载该行的嵌套包装及其隐藏样式节点，保留原文原子节点边界与撤销。所有实际文档更新都同步草稿状态，不再依赖 beforeinput 才解除原 HTML 保留；未编辑时仍保留原 HTML。
- 已发送文件夹中的单封邮件右键提供“再次编辑”，聚合/搜索结果按邮件实际来源文件夹判断；多选和其他文件夹不显示此项。打开时创建独立副本并沿用所属账户发件，保留主题、To/Cc、可恢复的 Bcc、正文和附件，不添加回复/转发前缀或再次套用默认模板/签名，不自动发送，也不修改原已发送邮件。
- “再次编辑”和服务器草稿共用完整 MIME 导入链路：本地原始邮件优先，缺失时显式获取完整原文；在阻塞任务解析并用富 HTML 粘贴同等级清洗器清洗与限定 CSS 作用域，恢复普通附件和经媒体类型/魔数验证的 CID 图片，不使用阅读器已改写的 HTML 或省略 CID 的附件摘要。任何下载、解析或大小校验失败都不留下部分草稿；沿用每附件 25 MiB、总附件 100 MiB、正文 5 MB 的上限。
- 新导入草稿的 editorJson 使用空 doc 内容表示尚未建立编辑树，前端首次由后端清洗后的 HTML 生成可编辑节点；后续优先使用已保存 JSON，首次编辑也保留表格、字体、字号和图片引用。附件内容写入在数据库事务之前完成，草稿与附件记录同一事务提交。Rust 在读取前和提交时复验账户、实际邮件位置及有效文件夹角色（含角色覆盖映射）。
- 服务器草稿保留 source_message_id 并复用已打开的本地编辑稿，继续沿用既有 Drafts APPEND 保存流程；再次编辑不设置 source_message_id，每次创建独立草稿与新发送任务。既有正在编辑的草稿不被重新导入覆盖。
- Bcc 优先取原 MIME；NextMail 发信的 Bcc 仅存在信封/本地草稿中，因此原 MIME 不含 Bcc 时，只在同账户存在字节一致的已发送 MIME 记录时补回本地 Bcc。服务器移除且本地无法匹配的密送信息无法恢复，不根据联系人或邮件头猜测。新发送生成新的 Message-ID/Date，不把原邮件当作回复目标。
- 关闭 Composer 只有取消、不保存、保存为草稿三个显式动作。
- 保存后排入 Drafts APPEND；确认后只定向刷新 Drafts，失败由后续同步修复。
- 回复/转发保持回复区、签名分隔、签名、空行、原始邮件元数据和完整原文的稳定边界。
- 新邮件同样在签名上方保留细分隔线；Composer 接收系统文件拖入并复用文件选择器的附件导入、安全校验和账户隔离链路。
- 原文保存在 `nextmailOriginalMessage` 原子节点的 `sourceHtml`，不进入 ProseMirror 邮件表格 schema。
- 模板/签名支持全局和账户范围；模板可保存 To/Cc/Bcc、邮件标题和正文，所有邮件内容字段均可留空。手动选择或四场景规则自动套用时逐字段只覆盖模板中的非空值，空字段保留草稿原值；账户模板复用自身账户联系人建议，全局模板编辑时只使用最近选中的单一账户提供候选，不合并跨账户联系人。每个范围一个默认签名和自动插入开关。
- Composer 图片进入账户隔离的内容寻址存储并以 CID 发件；远程图片不静默下载。
- SMTP 前生成不可变 MIME/Message-ID，写入 `raw/` 后创建持久化 `send_job`；重试复用相同 MIME。
- SendWorker 账户内 FIFO、账户间轮转；全局最多两封、每账户最多一封。SMTP 成功后独立 APPEND Sent，归档失败不得再次发信。
- 客户端头为 `X-Mailer: NextMail/1.2.1`；该值由 Cargo package version 自动生成，版本变化时同步核对各 manifest。

## 6. 安全边界

- TLS 严格验证系统信任链和主机名，不提供忽略证书错误选项。
- 明文 IMAP/SMTP 必须由用户明确确认，并在 Rust 边界复验。
- SMTP 测试不得发送邮件；IMAP 测试不得修改邮箱。
- HTML 邮件由 Rust 权威清洗，并在无 scripts、forms、same-origin、top-navigation、任意文件或任意网络能力的 sandbox iframe 中渲染。
- 深色适配不得改变上述隔离：Rust 只从原始 HTML 提取“作者支持深色”布尔信号并写入内部标记；前端只对清洗后的字符串使用惰性 DOM、CSSOM 与原生选择器匹配，邮件元素不挂入主 DOM，最终仍作为字符串交给 opaque iframe。
- 阅读 iframe 仅保留受宿主拦截的 `allow-popups`；外链经 Rust 再次校验后交给系统，WebView 始终拒绝创建外部页面。
- Tauri 发布构建只禁止对 `style-src` 自动追加资产 nonce/hash，使 `srcdoc` 继承的父 CSP 不会阻止经过 Rust 清洗的邮件 `<style>` 与行内样式；`script-src` 等其他指令仍保留 Tauri 的资产 CSP 加固，邮件 sandbox 和子文档 CSP 不变。
- 远程图片默认由邮件 CSP 阻止；显式允许后仍使用 `no-referrer`。
- CSS 网络 `url()`、`@import`、`@font-face`、固定遮罩、动画和变换继续移除。
- CID/`data:image` 只接受经过 media type、解码、文件魔数和大小预算验证的 PNG/JPEG/GIF/WebP/BMP。
- 只有正文实际引用且成功内联的 MIME part 才从附件列表排除。
- 富 HTML 粘贴必须先经 Rust 清洗和选择器作用域限定。
- 日志不得记录 `CommandError.params`、凭据、Token、邮件正文或服务器原始响应。
- Updater 只接受内置公开密钥验证成功的签名产物，不提供无签名降级。Geo 结果只用于本次清单路由，不持久化或写日志；反代只能改变传输地址，不能改变更新信任根。完整决策见 [ADR 0016](./adr/0016-signed-updates-and-regional-delivery.md)。
- Updater Release notes 是不可信输入：Rust 限制其长度，独立更新窗口仅解析受限 Markdown，不允许原始 HTML、图片或危险链接协议；HTTP(S) 外链仍须通过 Rust 受控 opener 复验。

任何邮件内容、协议、凭据、Capability、外链、文件或网络权限放宽都属于安全变更，必须补针对性测试；重大取舍新增或修订 ADR。

## 7. 前端与体验约定

- 业务页面优先组合 `src/components/ui/`；不暴露浏览器默认表单外观。
- 主题使用语义令牌，不在业务组件写死主题相关颜色。
- 未保存过外观偏好时默认跟随系统明暗模式；用户明确保存的系统、浅色或深色选择继续优先。
- 深色主题以 RGB 等值的零色度黑灰表面建立层级，不使用带明显蓝色偏向的底色；用户主题色只用于主操作、选中、焦点和必要状态，不得扩散为窗口背景基调。
- 全局 Lucide 图标默认使用经对比度校正后的主题主色；主操作、危险操作、成功/警告/错误状态及其他有色表面中的图标必须继承所在控件的语义前景色，保证可读性。
- 新生产文案同时提供 `zh-CN` 与 `en-US`，缺失时回退英文。
- UI 不显示调试说明、内部阶段名或临时占位文案。
- Windows 使用 Segoe UI/Microsoft YaHei UI，macOS 使用系统 UI/PingFang SC。
- 根目录 `app-icon.png` 是 README 与 Tauri 应用图标的唯一源图；更新后使用 `pnpm tauri icon app-icon.png` 统一刷新 `src-tauri/icons/`，不手工维护不同平台尺寸。
- 自绘标题栏使用不透明纯色语义表面和永久下边界，窗口标题居中，不显示标题前圆点。Windows 三个窗口按钮为 40×40 正方形，无间距连续贴合 WebView 顶边及右边，在普通、最大化与全屏布局中均可从右上角命中关闭；控件双击不冒泡触发标题栏最大化。macOS 继续使用原生交通灯。窗口失焦时只降低标题与自绘控件强调度，仍保留标题栏边界。
- 组件库支持 shadcn/ui Nova 与 Lyra：默认 Nova 使用 6px 基础圆角、32px 常规控件及 28px 小按钮；Lyra 保留直角、36px 常规控件及 32px 小按钮。两者共用 Neutral 黑白灰基础色与纯色表面，图标默认使用 Lucide；附件类型图标使用独立的文件类别颜色，显式亮暗主题和跟随系统均正确适配。按钮、输入框、卡片和头像无渐变及泛光，浮层仅保留克制中性阴影；字体继续使用平台原生字体。深色及跟随系统的深色表面均保持零色度，编辑器取色面板的功能性色谱不作为装饰性渐变移除。列表行、文件夹刷新及邮件详情图标工具栏使用无边框操作，文件夹和邮件行紧贴排列，邮件行不显示分隔边框。桌面层级统一使用主题表面与边界令牌；可调整窗格的分隔边界常驻可见，hover 与键盘 focus 只增强反馈，不承担首次发现职责。分栏拖拽命中区宽 6px、居中覆盖分隔线，与相邻滚动条命中区分离；侧栏折叠按钮隐藏时不响应鼠标，hover 或键盘焦点显示后才可点击。
- 用户选择的主题色作为持久化源色保留；应用到界面的主色按当前亮色/深色表面自动校正明度，并同步选择黑色或白色前景，使主色文字与主操作保持至少 4.5:1 对比度。跟随系统主题时应监听系统明暗变化并重新计算，不改写用户保存的源色。
- 通用标题和正文允许超长连续内容换行；固定窗口最小尺寸使用逻辑像素，主窗口在 920px 最小宽度下必须保留侧栏、列表和至少 372px 阅读区。操作按钮组允许换行，不得用溢出或截断隐藏关键操作。
- 所有模态与阻塞进度遮罩统一使用全局对话框层级，覆盖完整 WebView、位于 Windows 自绘标题栏之上并显式退出拖动命中区域；设置及账户配置中的布尔项统一使用带手柄的 Switch；SwitchField 把标题、说明和右侧开关关联为整行点击区，提供键盘焦点、选中与禁用反馈。成员多选和明文连接风险确认仍使用复选框。
- Portal 化的 Select、DropdownMenu 和 ContextMenu 统一使用高于 Dialog content 的浮层层级；从 modal 菜单打开 Dialog 时必须等菜单完成关闭后再挂载 Dialog，禁止让两套 pointer-event 锁在同一事件中重叠。
- Portal 浮层使用 Radix 的可用高度约束在当前视界内，项目过多时由其语义 viewport 原生滚动并显示细滚动条；不得用外层 `OverlayScrollArea` 破坏键盘定位。
- WebView 原生右键菜单全局禁用；只有显式接入应用 ContextMenu 的区域响应右键，禁止在空白区暴露浏览器菜单或开发工具入口。邮件详情右上角的更多菜单与邮件列表的单封右键菜单均提供 EML 另存为。
- 可点击控件统一使用桌面默认指针，不显示手型 pointer；文本选择、窗格缩放和拖动等非点击交互继续保留 I-beam、resize、grab 等语义指针。
- 不移除键盘焦点指示。普通操作与列表行仅在 `focus-visible` 时使用 1px 内描边，输入和选择等编辑表面使用克制的 2px 内反馈；鼠标点击不应产生截图中可见的粗外框。
- 紧凑横向工具栏只直接展示高频操作，低频操作收入有明确名称的更多菜单；不得依赖横向滚动条隐藏工具栏操作。富文本编辑工具栏按当前产品要求例外，全部操作分组直接展示并允许换行。
- 阅读区附件使用紧凑文件块，不显示“附件：”标题和行内操作按钮。单击始终执行安全打开，未下载时先按 MIME section 获取并在文件块上显示 spinner；右键菜单提供打开、打开方式、打开文件夹和另存为，“打开方式”在系统选择器实现前保持禁用。附件定位和另存为同样允许触发按需下载。
- 除上述 Portal 语义 viewport 与隔离的 HTML 正文 iframe 外，任何可能产生纵向滚动的容器统一使用 `OverlayScrollArea`：滑块绝对覆盖在容器右侧，不参与内容宽度计算，不为滑块预留 `padding`、gutter 或空白，出现与消失不得改变内容和分割线坐标；滑块宽 6px，仅在容器 hover 时显示，键盘焦点不得让指针移出后的滑块持续可见，并保持默认指针。业务组件只负责自身对称内容边距，禁止通过左右不对称边距给滚动条让位。HTML 正文按上文约定在既有留白内显示常显滑块。
- 邮件与联系人列表的单选项再次单击时取消选择；联系人当前项的左侧标识条与邮件列表保持同宽、同位置。文件夹长按排序在滚动内容中只渲染一个绝对定位的圆点加横线标记；相邻行无间距，同一插入边界从上行下半区或下行上半区命中时保持相同坐标，父文件夹的后插位置位于整个可见子树之后。
- 展开侧栏在“邮箱文件夹”上方显示同一滚动区内的“收藏夹”。收件箱在首次发现时默认收藏，其他真实文件夹可从右键菜单添加或移除收藏，状态按 `account_slot_id` 持久化；真实收藏文件夹排在两个虚拟收藏之前且仍保留在原文件夹树中，同一文件夹只高亮实际点击的收藏入口或文件夹树入口。“星标邮件”和“未读邮件”是不可移除的账号级虚拟收藏，不映射服务器文件夹，分别跨真实文件夹按时间倒序列出星标或未读邮件；“未读邮件”仍是默认入口，右键菜单只提供把所有含未读邮件的可选真实文件夹依次全部标为已读。展开侧栏中的文件夹整行均可点击选择，无子文件夹时为展开控件保留的左侧空白也属于点击区域；展开槽宽 12px，根级文件夹图标相对行左边缘缩进 16px；联系人、分区标题、真实与虚拟收藏及根级文件夹图标左侧对齐，子文件夹每级缩进仍为 16px。邮件列表左侧已读状态是独立可访问操作：未读为实心主题色圆点，已读为低强调度空心圆环，点击在已读/未读间切换；标记只保留单个 8px 实心点或空心圆，hover 不叠加外环，20px 点击区域保留键盘焦点提示。在“未读邮件”中打开或标为已读的邮件会保留在本次视图并更新为空心圆环，离开该视图后再次进入才按数据库结果移除。
- 文件夹与邮件列表中的 `ArrowUp` / `ArrowDown` 选择并聚焦相邻项目，同时阻止浏览器默认滚动；到达列表边界后保持当前项目。
- 再次点击当前已选文件夹只保持其选中状态，不清空邮件选择、阅读区或当前搜索；仅在文件夹 ID 真正变化时重置这些文件夹内状态。
- `X-Priority: 1/2`、`Importance: high`、`Priority: urgent/high` 与 `X-MSMail-Priority: high` 统一视为高优先级，邮件列表主题前和阅读区标题前显示带可访问名称的 `❗`；其他值按普通优先级处理。
- 普通文件夹提交邮件搜索后，在搜索框下显示“当前文件夹/全局”范围切换；“全局”只覆盖当前账户的全部可选真实文件夹，不跨账户。全局结果保留实际来源文件夹，打开、标记和移动等操作继续作用于该来源位置。
- 邮件列表或阅读详情中的联系人右键菜单选择“编辑联系人”时，在邮件工作区直接打开共享联系人编辑器，只按联系人主键读取摘要和 revision，不切换联系人工作区，也不查询最近往来邮件；Portal 菜单操作不得冒泡到邮件行并取消当前邮件选择，“打开联系人”仍进入完整联系人详情。
- 通知总开关关闭时，显示方式、时长、账户和文件夹等全部从属选项保持可见但不可操作；总开关自身始终可重新开启。
- 文件夹列表、账户管理页和通知文件夹选择弹窗是滚动条位置的布局例外：滚动容器向右延伸到侧栏外边距，等量 `content` 右内边距保持展开列表项宽度与折叠图标位置不变，使 6px 滑块位于列表项外侧，左右各留 5px；仍不得给 viewport 预留空间或让滑块改变列表项几何尺寸。邮件列表滑块位于行分割线右侧的 20px 空隙正中，左右各留 7px；两处滑块命中宽度均为 8px，与分栏拖拽命中区分别保留 2px / 4px 间隔。
- 保留平台差异：仅 Windows 显示 WebView 自绘窗口按钮；macOS 使用原生交通灯，其他带系统装饰的平台使用原生窗口控制。
- 邮件 HTML 与 Composer 原文不进入主 React DOM；保真优化不能越过安全边界。
- 邮件深色模式优先信任作者的 `color-scheme`、`supported-color-schemes`、`prefers-color-scheme: dark` 或 Outlook `data-ogsc` / `data-ogsb` 适配信号；其他邮件对清洗后允许保留的 `color`、`background-color` 与四侧 border color 静态计算 cascade，并把安全清洗后保留的 `bgcolor`、`font[color]`、`hr[color]` 及表格 `bordercolor` 纳入同一过程。带色背景先限制暗色表面亮度；文字对比度不足时优先继续压暗其有效带色背景以保留作者文字色，仍不达标才最小调整文字明度，最终保持至少 4.5:1；作者边框相对有效背景至少保持 3:1。默认白色邮件表面映射为与 App 阅读面板相同的 `#171717`，阅读区保留外围内边距但不形成异色框；阅读器为未声明颜色的现有边框提供统一可见兜底，图片与视频保持清洗后的原样。
- 浅色邮件同样复用安全静态 cascade，只把不透明纯白作者背景映射为阅读面板的 `#ffffff`；近白色、品牌底色、图片和视频保持原样。
- 联系人、邮件发件人与账户入口复用主题圆角的纯色身份头像；头像与文本裁切边界保持独立。

## 8. 依赖、Git 与交付约定

- Node.js 只使用 pnpm。
- 当前不使用 Python；未来需要时只用 uv 管理依赖和执行环境。
- Rust 只在 `src-tauri` 单一 package 中工作。
- 新依赖优先 MIT、Apache-2.0、BSD、ISC；其他许可必须先确认并按需更新第三方说明。
- 不提前开发当前范围外行为，不自行扩展依赖、安全策略或重大 UI 决策。
- 未经明确要求，不 commit、push、创建/移动 tag、改远端、签名或发布。
- 不用 reset/checkout 覆盖工作区，不清理无关文件。
- 正式测试和测试语料长期保留；临时探针、凭据、日志、截图、coverage 和临时数据在验证后清理。
- `dist/` 和 `src-tauri/target/` 是正常增量缓存，默认保留。
- Git 历史承担逐提交细节；`docs/iterations.md` 只按日期保留简短开发摘要。
- 发布新版本时保持两个顺序提交：先提交已经验收的功能、测试与实现文档，再单独提交版本号、`CHANGELOG.md` / `CHANGELOG_EN.md` 和发布记录；不得把整轮功能变更与发布准备压进同一个 commit。
- `CHANGELOG.md`（简体中文）与 `CHANGELOG_EN.md`（英文）面向最终用户，必须成对维护，使用容易理解的非技术语言，描述用户能感知的改进、修复和新增能力，不写代码、模块、内部实现或提交层面的变动，也不写版本营销标题。例如大型文件夹同步的改动应写成“优化同步大型文件夹时的内存占用”。
- 既有 iteration 作为历史保留，最后一份为 `2026-08-21-02-unread-view-and-sync-feedback.md`；此后不再新增计划文件。
- 不重新建立会话 handoff、独立 changes 流水账或重复的 architecture/technical-reference/master-plan。

## 9. 开发、验证与发布

### 安装与运行

```powershell
pnpm install
pnpm tauri dev
```

`pnpm tauri dev` 是桌面联调入口并复用 Rust 增量缓存。纯浏览器层可用 `pnpm dev`，但不能替代 Tauri Command、Capability、Keyring、文件选择器和窗口生命周期验收。

Tauri 的 npm API 与 Rust `tauri` 必须保持相同主版本和次版本，补丁号可以不同。对话框插件的 npm 与 Rust 包也按各自的主版本和次版本对齐。当前 Tauri API、CLI 和 Rust `tauri` 锁定为 `2.13.0`，两个对话框包锁定为 `2.9.0`。`tauri-build` 与各插件独立编号，通知插件最低为 `2.8`。跨次版本升级时同步更新 `pnpm-lock.yaml` 与 `src-tauri/Cargo.lock`，CI 在前端测试前检查两组 npm/Rust 配对版本。

日常不运行 Tauri bundle；仅在用户明确要求发布或打包时执行。

### 自动验证

前端：

```powershell
pnpm test
pnpm build
```

Rust：

```powershell
Push-Location src-tauri
cargo fmt --all -- --check
cargo test --offline --locked
cargo clippy --offline --locked --all-targets -- -D warnings
Pop-Location
```

最终：

```powershell
git diff --check
```

没有根 Cargo Workspace，不运行 `cargo test --workspace`。纯文档修改至少检查 Markdown 本地链接、陈旧引用和 `git diff --check`，无需运行产品构建或 Tauri bundle。

### GitHub Release

`.github/workflows/release.yml` 只响应 `v*` tag push，构建 Windows x64、Ubuntu 22.04 x64、macOS Intel x64 和 macOS Apple Silicon arm64；四组产物上传同一草稿 Release，全部成功后才公开。

每次 Release 正文从根目录 `CHANGELOG.md` 提取与当前 tag 匹配的版本段落，不使用 GitHub 自动生成的固定日志。

发布构建由 `tauri-action` 生成、签名并上传各平台 updater 产物，但不使用其自动 `latest.json`。每个构建任务把本地 `.sig` 作为 workflow artifact 交给最终发布任务；macOS 两个架构的本地签名同名，上传 workflow artifact 前必须按矩阵架构规范化为与 Release 资产一致的 `_aarch64.app.tar.gz.sig` 或 `_x64.app.tar.gz.sig`。最终任务从对应 `CHANGELOG.md` 版本段落、当前 Tag、固定平台映射和实际签名自行生成标准 `latest.json`，再派生只为每个公开下载 URL 前置 `https://proxy.next-mail.app/` 的 `latest-cn.json`。两个清单必须通过版本、11 个平台键、签名和 Tag 下载前缀验证，随后在同一步上传并公开草稿 Release，任何缺失或歧义都保持草稿并失败。客户端同时配置直连与反代清单：CN 优先反代，其他地区及 Geo 失败时优先直连，另一地址作为备用。`TAURI_SIGNING_PRIVATE_KEY` 与密码只来自 GitHub Secrets，公开验证密钥由 `NEXTMAIL_UPDATER_PUBLIC_KEY` Repository Variable 注入并固化进客户端；缺少公开密钥或私钥时发布必须失败。

- 普通分支 push、pull request、手动 dispatch 不触发发布。
- macOS ad-hoc identity `-` 不等于正式签名或公证。
- 不为测试工作流随意创建/推送 tag。
- 用户明确说“发布”且未指定版本时，以仓库最新有效 `vMAJOR.MINOR.PATCH` tag 为基准自动递增 patch 版本，同步应用版本后提交、推送、创建并推送新 tag；指定版本时使用指定版本。
- 发布 tag 成功推送到远端即完成代理侧发布动作；默认不等待 GitHub Actions 构建结束，后续失败由用户提出后再排查，除非用户明确要求持续跟踪。
- 官网自动联动：`release.yml` 的 `publish` 任务公开 GitHub Release 后，通过 `repository_dispatch`（事件 `nextmail-release-published`，使用仓库 Secret `WEBSITE_DISPATCH_TOKEN`）自动触发 `nextmail-dev/nextmail-website` 的 `.github/workflows/sync-release.yml`；官网工作流自动拉取最新 Release 资产与对应 tag 的 `CHANGELOG.md`、`CHANGELOG_EN.md`、`README.md`、`README_ZH.md`，生成无标题双语更新日志、执行全量校验并推送 `main` 触发 Cloudflare Pages 自动部署。未配置 `WEBSITE_DISPATCH_TOKEN` 时仅打印警告，不阻断已发布的 Release。

## 10. 长期记忆与已知限制

- SQLite schema 1 与数据目录标记格式 1 是独立概念。
- 默认同步全部可选文件夹邮件头、`BODYSTRUCTURE`、附件元数据和每封最多 8 KiB 的文字 section 预览；同一批相同 section 的 UID 合并请求，预览不读取附件、不保存为完整正文。检测到会污染连接的非标准结构响应后，当前进程内按账户禁用 `BODYSTRUCTURE` 并有界重连，正文和附件改走完整邮件回退，列表预览使用占位符。正文预取开关不是新调度入口。
- 每账户动态自适应 IMAP 会话预算（`2..8`，硬上限 `12`，叠加服务商提示与持久化安全天花板），全局跨账户上限 `24`，并始终预留交互容量且支持交互排队时同步 worker 主动让位；健康同步会话可经 `NOOP` 逐条校验复用。
- 搜索支持当前账户内的当前文件夹或全部可选文件夹，不做跨账户或会话聚合；1–2 字符的无结果、稀有结果查询仍是目标范围内的顺序检查，是否需要额外短字符倒排索引应以大型真实数据库基准决定。
- 通知默认使用自有窗口，可在设置中切换为系统通知：Windows/Linux 与未打包的 macOS 开发进程通过官方 `tauri-plugin-notification` 插件发送与回调；打包为 `.app` 的 macOS 应用直接通过原生 `UNUserNotificationCenter` 及其常驻 Delegate 请求权限、投递通知并处理横幅/通知中心点击，点击时在主线程恢复并激活应用（`unhide` + `activate` / `activateIgnoringOtherApps`）与主窗口，再凭一次性随机 Token 定位对应邮件并标记已读。
- Vite 主入口仍有大于 500 kB 的 chunk 警告；不要把全局拆包混入无关阶段。
- 前端没有 ESLint/Prettier。常规 `main` 推送与 PR 由 `.github/workflows/ci.yml` 运行前端 `pnpm test` / `pnpm build` 与 Linux/Windows/macOS 三平台 Rust `fmt` / `test` / `clippy` 校验（不做 Tauri 打包）。`.github/workflows/security.yml` 负责 CodeQL（JS/TS + Actions）、`src-tauri/deny.toml`（RustSec 漏洞与许可证白名单）、`pnpm audit` 与 PR 依赖审查。Renovate 每周一分组提交依赖更新，保留 3 天冷静期和人工合并。Tauri 前后端同组提议升级，Cargo 识别为破坏性更新的 `0.x` 跨版本升级单独审查。
- 日志在应用本地数据目录的 `logs/nextmail.YYYY-MM-DD.log`，按日滚动，最多保留 14 个日志文件；写入队列上限 1,024 条，正常退出时显式刷新。文件日志无法初始化时退回 stderr，不因日志初始化 panic。只接收 NextMail 自身 tracing target，避免 `RUST_LOG` 打开第三方协议内容日志。同一错误码/来源/原因在 60 秒内合并，下一条同类日志携带被抑制数量；去重表最多 256 项。前端上报最多 4 个并发、128 项去重状态，Rust 再验证代码与分类并限流；原始异常文本、堆栈、params 和 panic payload 均不写入日志。未分类错误保留类型和来源，不根据原始文本猜测原因。
- 远程图片代理/缓存、CSS 背景图和 Web Font 未实现。
- Windows 正式代码签名与 Apple Developer 签名/公证仍未实现；updater 产物签名只用于应用内更新完整性，不能替代操作系统代码签名与公证。
- Linux 托盘的底层 AppIndicator 不提供图标点击事件，无法像 Windows/macOS 一样用单击直接恢复主窗口；左键打开菜单后选择“显示主界面”。

## 11. 开发记录、ADR 与文档维护

- `iterations/` 只读保留截止 `2026-08-21-02` 的历史开发计划；判断当前行为始终以本文和代码为准。
- 此后不再编写开发计划。实际完成的开发统一写入 [`iterations.md`](./iterations.md)，每个自然日一个二级标题，日期倒序排列并将新日期区块插在文件顶部；每项用 `- [ ]` 和几句话概括变更及关键实现方法，只有用户明确验收后才改为 `- [x]`。
- ADR 只解释长期架构/安全理由，不是默认必读清单；索引见 [`adr/README.md`](./adr/README.md)。ADR 0001 作为已被取代的历史决策保留，当前单一 Tauri Rust package 边界以 ADR 0006 为准。
- 当前能力、技术栈、目录、数据格式、运行语义、限制或开发约定变化时更新本文。
- 重大架构/安全取舍新增 ADR；已有决定变化时更新状态和修订说明。
- 第三方资源或许可变化时更新 [`third-party-notices.md`](./third-party-notices.md)。
- 根 README 面向用户和贡献者，精确技术事实链接本文。
- 不再创建会话式交接文档、独立 change 流水账、重复技术参考或总体计划。
- 每日记录与 Git 历史承担变更追踪；只有跨迭代继续有效的事实进入本文或 ADR。
