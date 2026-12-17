<p align="center"><img src="docs/icons/final/rift.svg" width="96" alt="Rift 徽标"></p>

<h1 align="center">Rift</h1>

<p align="center"><b>适用于 Windows 11 的原生连接管理器：SSH、SFTP、FTP/FTPS、RDP 和本地 Shell。</b><br>
GPU 渲染，使用 Rust 编写。一个小巧的 exe，没有 Electron，没有云。</p>

<p align="center">
  <a href="https://github.com/MinecollYT/rift/releases"><img src="https://img.shields.io/github/v/release/MinecollYT/rift?label=release&color=7c3aed" alt="最新版本"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-7c3aed" alt="Windows 11 x64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-PolyForm%20Strict%201.0.0-7c3aed" alt="许可证：PolyForm Strict 1.0.0"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.ru.md">Русский</a> · <b>简体中文</b> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/hero-light.png">
  <img src="docs/screenshots/hero.png" alt="Rift 主窗口：侧边栏中是连接文件夹，其下是服务器小组件；三个标签页，当前标签页拆分为显示 fastfetch 的 SSH 终端和同一服务器的 SFTP 文件面板">
</picture>

<div align="center">

### 下载

**[最新版本中的 Rift-Setup.exe](https://github.com/MinecollYT/rift/releases/latest)** · Windows 11 x64 · 按用户安装，无需管理员权限

</div>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>~260 ms</h3>冷启动到首帧<br><sub>20 个文件夹中有 500 个连接</sub></td>
    <td align="center" width="25%"><h3>~435 ms</h3>50 ms 延迟下的密钥登录<br><sub>Windows 版 OpenSSH：~540 ms</sub></td>
    <td align="center" width="25%"><h3>0</h3>配置文件中的机密<br><sub>仅使用 Windows 凭据管理器</sub></td>
    <td align="center" width="25%"><h3>0</h3>遥测、帐户<br>或云<br><sub>仅有更新检查，可以关闭</sub></td>
  </tr>
</table>

## 为什么选择 Rift

- **一个窗口，涵盖进入机器的所有方式。** SSH 终端、SFTP 和 FTP 文件面板、RDP
  桌面、本地 Shell 和小型网络工具，并排显示在标签页和拆分窗格中。
- **速度快，并且可以测量。** 在有 500 个连接时，首帧约需 260 ms；在 50 ms 延迟下，密钥登录比 OpenSSH 快约 100 ms。参见[性能](#性能)。
- **机密保存在 Windows 保存机密的地方。** 密码、密码短语和导入的密钥都保存在
  Windows 凭据管理器中。配置中只有主机名，没有凭据。
- **对主机密钥非常严格。** 未知的密钥会在你信任之前显示出来，更改过的密钥会阻止连接。没有可以关闭这一点的开关。
- **适合你已经熟悉的工具。** 可从 `~/.ssh/config`、PuTTY、MobaXterm、WinSCP 和
  XPipe 导入，并可从 Windows Terminal、MobaXterm、Royal TS、PuTTY 或 tmux 的快捷键预设开始。

## 功能

<table>
  <tr>
    <td width="50%" valign="top"><a href="docs/animations/connect-hostkey.gif"><img src="docs/screenshots/connect.png" alt="打开 web-01：未知主机密钥对话框显示 127.0.0.2:22 的 SHA256 指纹，以及“取消”和“信任并连接”"></a><br><b>连接</b><br>单击后标签页立即打开；未知的主机密钥会先显示其指纹。<a href="docs/animations/connect-hostkey.gif">观看动画</a>。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/connection-editor.png" alt="web-02 的连接编辑器：协议 SSH 及简短提示，主机、端口、已保存的身份、文件夹、颜色标记和图标，跳转主机 bastion，以及本地端口转发 8080 到 127.0.0.1:80"><br><b>连接编辑器</b><br>SSH、SFTP、FTP、FTPS 和 RDP，支持跳转主机和端口转发。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-gutter.png" alt="终端中每条命令左侧有一个彩色竖条：ls、git pull、uptime 和 df 为绿色，cat /etc/shadow 为红色，因为它因 Permission denied 而失败"><br><b>命令块</b><br>绿色竖条表示成功，红色表示命令失败；悬停时显示退出代码和耗时。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-sticky.png" alt="滚动到 journalctl 的长输出中，命令行固定在顶部，右侧显示 Exit 0"><br><b>固定的命令标题</b><br>滚动浏览输出时，命令会一直停留在顶部。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-history.png" alt="终端上方的命令历史记录选择器，列出 journalctl -u nginx -n 80、df -h、uptime、cat /etc/shadow、git pull 和 ls -la，提示为 Enter：插入到提示符处，Shift+Enter：运行"><br><b>命令历史记录</b><br>Ctrl+Shift+R 列出过去的命令；Enter 插入，Shift+Enter 运行。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/file-permissions-light.png" alt="浅色主题：shop files 连接在 /var/www/shop 中的 SFTP 标签页，包含大小、修改日期、权限、所有者和组列，以及 deploy.sh 的权限对话框，其中有八进制 750、读取/写入/执行复选框，以及所有者和组下拉列表"><br><b>文件面板</b><br>SFTP、FTP 和 FTPS，位于终端旁边或在自己的标签页中。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/rdp.png" alt="office-pc 的 RDP 标签页，要求输入用户名和密码，带有“取消”和“连接”"><br><b>远程桌面</b><br>Rift 自己的 RDP 客户端；服务器证书会像主机密钥一样被检查。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/docking.png" alt="web-01 终端窗格被拖到文件面板上方；目标窗格的右半部分高亮显示为放置区域"><br><b>停靠</b><br>将标签页和窗格放到任意窗格的任意一侧，或放入单独的窗口。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/key-manager.png" alt="“设置”>“身份”：deploy key 身份，以及 SSH 密钥列表，其中展开了一个密钥：类型、注释、SHA256 和 MD5 指纹、文件、randomart，以及用于复制、另存为 RFC 4716 或 PuTTY、更改密码短语或注释、添加到代理和复制到服务器的按钮"><br><b>密钥管理器</b><br>每个密钥都有指纹和 randomart；可生成、转换、复制到服务器。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/macro-confirm.png" alt="确认对话框“运行 Restart nginx？”，键入到 web-01 和 web-02，显示两行内容，每行末尾有一个 Enter 符号，以及“取消”和“运行”"><br><b>宏</b><br>为一个或多个会话保存的命令，运行前会原样显示。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/settings-widgets.png" alt="“设置”>“小组件”：CPU 2 秒、RAM 10 秒、磁盘 1 分钟、负载 10 秒、网络 2 秒、运行时间 1 分钟和系统 5 分钟，每项都有位置（侧边栏或状态栏）、开关和用于重新排序的箭头"><br><b>服务器小组件</b><br>CPU、RAM、磁盘、网络等，通过已打开的 SSH 连接读取。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/import-preview.png" alt="从 MobaXterm 导入的预览：将导入四个会话（SSH、RDP、FTP 和 Work / Lab 中的一个），跳过一个 VNC 会话，因为 Rift 不支持 VNC；不会导入已保存的密码"><br><b>导入</b><br>从 ssh config、PuTTY、MobaXterm、WinSCP 和 XPipe 导入，并提供预览。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/command-palette.png" alt="主窗口上方的命令面板，列出每个已保存连接的“连接”条目及其主机，以及“在右侧拆分中连接”条目"><br><b>命令面板</b><br>对连接、宏、标签页操作和设置进行模糊搜索。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/welcome.png" alt="欢迎页面的“自定义”视图：你之前使用什么（Windows Terminal）、从 ~/.ssh/config 导入连接、语言、主题、强调色、终端字体和字号，并带有实时预览"><br><b>欢迎页面</b><br>选择你之前使用的工具，Rift 会匹配它的快捷键以及复制和粘贴方式。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-port-check.png" alt="“工具”标签页，对 127.0.0.2 检查 22、80、443、3306、5432 和 8080 端口：22 开放 (ssh)，其余关闭"><br><b>端口检查</b><br>支持列表和范围，显示开放、关闭和被过滤的端口及服务名称。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-passphrase.png" alt="处于密码短语模式的密码生成器：六个首字母大写的单词加一个数字，约 68 位熵"><br><b>密码和密码短语生成器</b><br>剪贴板会在 30 秒后再次清除（可配置）。</td>
  </tr>
</table>

- **连接**：SSH、SFTP、FTP、FTPS 和 RDP，放在带有颜色标记和图标的文件夹中，可按名称排序或通过拖放排序，支持链式跳转主机，以及本地、远程和 SOCKS5 端口转发。
- **终端**：标签页和拆分窗格、真彩色、回滚搜索、突出显示规则、会话日志，以及本地 Shell（PowerShell、cmd、WSL）。
- **Shell 集成**：通过 OSC 133 提供命令块、在提示符间跳转、长时间命令完成时发出通知。
- **文件**：SFTP、FTP 和 FTPS 面板，带传输队列、安全上传、权限、在你自己的编辑器中编辑，以及跟随 Shell 的文件夹。
- **远程桌面**：支持 TLS 和 NLA 的 RDP，适应标签页大小，完整键盘，双向文本剪贴板。
- **停靠和窗口**：任意内容放入任意窗格，拖动即可拆分或合并，可分离为独立窗口。
- **工具**：端口检查、TCP 和 ICMP ping、DNS 查询、密码和密码短语生成器。
- **密钥和身份**：可重复使用的登录信息、类似 PuTTYgen 的密钥管理器、`.ppk` 转换、`ssh-copy-id`、Windows OpenSSH 代理或 Pageant、需主动开启的代理转发。
- **宏**：可按连接、文件夹或全局设置，支持占位符和可选的确认步骤。
- **服务器小组件**：在侧边栏或状态栏中显示 Linux 服务器状态，无需在服务器上安装任何东西。
- **导入和共享**：从 ssh config、PuTTY、MobaXterm、WinSCP 和 XPipe 导入；配置文件导出，可选加密。
- **快速连接和快捷键**：在输入框或面板中使用 `user@host`，需主动开启的 `ssh://` 链接，五个快捷键预设，每个按键都可重新绑定。
- **外观和设置**：浅色、深色、强调色、云母、亚克力或图片背景、配置文件、便携模式、十种界面语言。

[全部功能详解](#全部功能) · [默认快捷键](#默认快捷键) · [安全模型](#安全模型)

## 全部功能

单击某个区域即可展开。

<details>
<summary><b>连接和协议</b></summary>

- 连接类型：**SSH**（终端）、**SFTP**（仅文件面板）、**FTP**、**FTPS**（显式和隐式）以及 **RDP**。本地 Shell 从 + 菜单打开（见“终端”）。
- 侧边栏支持文件夹和子文件夹、颜色标记（9 种颜色），以及一个随输入即时筛选的搜索框，并保留每个匹配项的文件夹路径。
- 按名称排序，或按你自己的顺序排序：将连接和文件夹拖到另一项的上方、下方或文件夹内（Alt+上/下方向键，右键菜单中的“移到文件夹...”），并可在通知中“撤消”。该顺序会随配置文件导出一并带走。
- 删除连接或文件夹时会显示带“撤消”的通知：该条目会连同其所有设置回到原来的位置，文件夹会带回其内容，已保存的密码和密码短语会保留到通知消失为止。
- 连接和文件夹的图标：约 240 个可选（Lucide 符号，以及 Debian、Proxmox、Docker 或 PostgreSQL
  等操作系统和服务的徽标），可用英语和你的界面语言搜索，并随颜色标记着色。侧边栏和标签页都会显示它们。
- 双击或按 Enter 在新标签页中打开连接，按 Shift+Enter 在当前窗格旁边的拆分中打开。对文件夹使用“全部打开”会将其中的每个连接都作为标签页打开。
- 右键菜单：打开、在右侧或下方拆分中打开、编辑 (F2)、复制、删除 (Del)、新建连接、新建文件夹、编辑文件夹（名称和图标）、更改图标。删除文件夹会将其内容上移一级，不会丢失任何连接。
- 连接字段：名称、主机、端口、凭据、文件夹、颜色标记、图标、备注、启动命令（登录后运行）、保持连接间隔、跳转主机、端口转发、代理转发和 Shell
  集成模式。编辑器会为每种协议显示简短提示，并且只显示该协议用到的字段。
- 跳转主机 (ProxyJump)，也可串联。每一跳都会检查自己的主机密钥，并使用自己的身份登录。已删除或损坏的跳转主机会显示带原因的警告图标。
- 每个连接的端口转发：本地 (`-L`)、远程 (`-R`) 和动态 SOCKS5 (`-D`)。
- 单击后标签页立即打开，并在 Shell 就绪前显示“正在连接到 ...”。失败或中断的会话会显示原因，并提供“重新连接”、“关闭”和“编辑连接”。
- 侧边栏中可选的可访问性圆点（“设置”>“连接”>“工具”）。

</details>

<details>
<summary><b>终端</b></summary>

- 标签页和任意布局的拆分窗格（向右拆分、向下拆分），可用键盘移动焦点和调整窗格大小，复制标签页，转到标签页 1 到 8。
- 256 色和真彩色、宽字符和非 ASCII 文本（变音符号、CJK、emoji）、vim 和 htop
  等全屏程序、回滚、每个窗格独立缩放、全屏 (F11)。
- 搜索输出和回滚内容 (Ctrl+Shift+F)：区分大小写、正则表达式、匹配计数、突出显示所有匹配项。
- Windows Terminal 样式的复制和粘贴（选择，Ctrl+Shift+C / V，没有选区时 Ctrl+C 为
  SIGINT，右键菜单）或 PuTTY 样式（选中即复制，右键单击即粘贴）。
- 字体系列、字号和行高，光标样式（竖线、方块、下划线）和闪烁、回滚长度、响铃（关闭、闪烁、声音）。
- 突出显示规则：用你选择的颜色标出单词或正则表达式（有错误、警告和成功预设）。仅影响显示，复制和搜索看到的是纯文本。
- 类似 PuTTY 的会话日志：可按连接或对所有会话启用，从标签页的右键菜单开始和停止，纯文本（去除颜色）或原始格式。Rift 自己的登录提示绝不会进入日志，但回显的输入会。正在记录日志的标签页会显示闪烁的红点（关闭 Windows 动画时为静态；在拆分中也显示在窗格标题上），其工具提示会给出文件名。
- 本地 Shell 标签页：PowerShell 7、Windows PowerShell、cmd、每个 WSL 发行版以及你自己的配置文件（程序、参数、起始文件夹、环境变量）。Ctrl+Shift+L 打开默认的那个；拆分、搜索、突出显示以及复制/粘贴的工作方式与 SSH 标签页相同。

</details>

<details>
<summary><b>Shell 集成</b></summary>

Shell 集成使用 OSC 133，即 VS Code、Windows Terminal 和 iTerm2 使用的同一种标记，并将输出变成命令块：

- 每条命令左侧有一个彩色竖条（绿色表示成功，红色表示错误），悬停时显示退出代码和耗时，单击竖条会选中输出。
- 滚动浏览长输出时，命令会固定在顶部；单击即可跳转到它。
- Ctrl+上 / Ctrl+下 在提示符之间跳转。可从右键菜单、面板或快捷键复制命令或其输出。
- 命令历史记录选择器 (Ctrl+Shift+R)：Enter 插入，Shift+Enter 运行。仅保存在内存中。
- 失败命令的更正建议：输入 `gti status` 后，光标旁会出现一个小小的 `git status`。按 Tab 或单击即可插入，按 Esc 或继续输入则会隐藏；它绝不会自行运行。在你的电脑上根据内置规则计算得出（灵感来自 [thefuck](https://github.com/nvbn/thefuck)），可以关闭。<br>
  <img src="docs/screenshots/command-fix.png" alt="build-01 的终端：gti pull 因 command not found 失败并带有红色竖条，新提示符的光标旁有一个小框，提供 git pull 并带有 Tab 键提示" width="720">
- 当长时间命令（默认 10 秒）在其标签页不在视图中时完成，会发出通知；单击会让该窗格获得焦点。
- 设置方式，可全局设置，也可按连接设置：自动（默认；Rift 在登录后向会话发送一个单行小脚本，适用于
  bash、zsh 和 fish；不会在服务器上写入任何内容，同时会开启跟随文件夹）、关，或手动（将这些行复制到 `.bashrc`、`.zshrc`、`config.fish` 中）。已经发送这些标记的 Shell（starship、VS Code 设置）无需任何设置。本地 PowerShell 标签页也支持，并有自己的开关；不支持 cmd。“自动”也适用于你在其中用 `sudo su -`、`sudo -i` 或 `su - user` 打开的其他用户的 Shell。4.4 之前的 bash 不会报告命令何时开始，因此在这样的 Shell 中没有命令历史记录、更正建议，也不会在切换用户后进行设置。

</details>

<details>
<summary><b>文件：SFTP、FTP 和 FTPS</b></summary>

- SSH 标签页的文件面板 (Ctrl+Shift+E)：通过同一登录使用 SFTP，位于终端旁边。
- 作为仅文件标签页的 SFTP 连接：完整的 SSH 登录（密钥、代理、跳转主机、主机密钥检查），没有终端。可使用 `sftp://` 快速连接。
- 作为仅文件标签页的 FTPS（显式和隐式）和普通 FTP。普通 FTP 会先发出警告（每次、每次启动一次或从不，另有“对此连接不再询问”）。FTPS 证书可以固定（宽松或严格模式）。
- 浏览、排序、重命名、删除、新建文件夹、拖放上传、下载，带进度和取消功能的传输队列。上传会先写入 `.rift-part` 文件，因此失败的上传绝不会破坏旧文件。
- 权限对话框（八进制或复选框，setuid/setgid/sticky，文件夹也支持递归），带所有者和组 (SFTP)，另有所有者、组和权限列。FTP 使用 `SITE CHMOD`。递归更改绝不会跟随期间被替换进来的链接。
- 工具栏提供常用操作；窗格较窄时，它们会移入溢出菜单。
- 在你的编辑器中打开远程文件：保存时 Rift 会再次上传，如果服务器上的副本已更改，则会先询问。只有纯文本类型会交给默认应用，其他文件都用记事本打开。
- 跟随文件夹：面板跟随 Shell 的当前文件夹（OSC 7，可在工具栏中切换；Rift
  会显示要添加到你的 Shell 的那一行，或在 Shell 集成设为“自动”时自行设置）。

</details>

<details>
<summary><b>远程桌面 (RDP)</b></summary>

- RDP 连接以标签页打开，使用 Rift 自己的客户端 (IronRDP)：TLS 和 NLA/CredSSP，用户、密码和域来自身份或自有凭据，适应标签页大小（远程桌面跟随标签页大小）或固定大小。
- 服务器证书像 SSH 主机密钥一样被检查：未知的会连同其指纹一起询问，更改过的会被阻止。
- 当远程桌面获得焦点时，键盘（包括 Windows 徽标键和 AltGr）和鼠标会发送到远程桌面；Ctrl+Alt+Home 将键盘交还给 Rift，Ctrl+Alt+Del 是一个按钮。双向文本剪贴板。

</details>

<details>
<summary><b>停靠和窗口</b></summary>

- 任意内容放入任意窗格：SSH 和本地终端、RDP 桌面、SFTP/FTP 文件面板、工具和设置，每个都在自己的窗格中并有自己的标题。可在拆分中打开其中任意一个（侧边栏菜单、面板、+ 下拉菜单）。
- 拖动标签页，或拖动窗格的标题，放到某个窗格上，并放在其一侧（在那里拆分）或中间（放在它旁边）。将窗格放到标签栏上会成为独立的标签页，放到另一个标签页上则会并入该标签页。拖动分隔条调整大小（双击：50/50），在其标签页内最大化窗格 (Ctrl+Shift+Z)，从面板交换窗格。会话在移动过程中保持运行。
- 分离窗口：将标签页或窗格拖出窗口，使其成为独立窗口，或拖到另一个 Rift
  窗口上（右键菜单和面板中也可以）。终端和 RDP 可在窗口之间移动；文件面板、工具和设置留在原窗口。

</details>

<details>
<summary><b>工具</b></summary>

- “工具”标签页：端口检查（列表和范围，并提示只扫描你自己的主机）、TCP 和 ICMP
  ping、DNS 查询、密码生成器和密码短语生成器（EFF 词表）。
- 复制的密码会在设定的时间后从剪贴板中清除（默认 30 秒，0 = 从不）。

</details>

<details>
<summary><b>密钥和身份</b></summary>

- 身份是可重复使用的登录信息：用户名加密码、私钥或 SSH 代理。连接选择其中一个，或使用自己的用户名和登录方法。留空的用户名会在连接时询问。
- 密码：保存在 Windows 凭据管理器中，或每次连接时询问。
- 密钥：导入文件、粘贴密钥（OpenSSH 或 PEM）、生成一个，或指向磁盘上的密钥文件（只存储路径）。可选保存密码短语。一键复制公钥。
- 类似 PuTTYgen 的密钥管理器（“设置”>“身份”）：`~/.ssh` 中、身份中和代理中的每个密钥，显示类型、位数、SHA256/MD5 指纹和 randomart。可生成 Ed25519、ECDSA 或 RSA
  密钥，更改密码短语或注释，添加到代理，创建身份。
- 转换：PuTTY `.ppk` (v2、v3) 与 OpenSSH 互转，PEM/PKCS#8 转 OpenSSH，公钥转为 OpenSSH
  或 RFC 4716。PuTTY 导入会按需转换 `.ppk` 密钥。
- 通过已打开的标签页将公钥复制到服务器（类似 `ssh-copy-id`），不会产生重复。
- SSH 代理：Windows OpenSSH 代理或 Pageant，可选仅限一个公钥。
- 代理转发 (`ssh -A`)：按连接设置，默认关闭，仅转发到目标（绝不转发给跳转主机）。在你连接期间，该服务器上的 root 可以使用你的密钥；编辑器会给出警告。配置文件和 ssh config 导入绝不会开启它。
- 可选的“记住已解锁的密钥”：解锁一次的密钥会以解密状态保留在内存中，直到 Rift 关闭，因此之后的连接会跳过密码短语提示。默认关闭，绝不写入磁盘。

</details>

<details>
<summary><b>宏</b></summary>

- 按连接、按文件夹或全局保存的命令，可从标签栏、右键菜单、面板、Ctrl+Shift+M 或它们自己的快捷键键入到会话中。
- 占位符（`{host}`、`{user}`、`{input:...}`），可选同时发送到多个会话。
- 每个宏可设“运行前询问”：显示将要键入的确切文本，将 Enter、行尾空格和隐藏字符变得可见，同时显示目标会话，并等待“运行”。含有控制字符的宏总会询问。

</details>

<details>
<summary><b>服务器小组件</b></summary>

- 当前标签页服务器的 CPU（含历史）、RAM 和交换区、负载、磁盘、网络、运行时间和操作系统，以及你自己的命令小组件，显示在侧边栏或状态栏中。
- 通过已打开的 SSH 连接读取，无需在服务器上安装任何东西。仅支持 Linux 服务器。
- 每个内置小组件都有自己的刷新间隔（1 秒到 5 分钟）；到期的值共用每个周期的一条命令。只轮询当前标签页的服务器，且仅在 Rift 未最小化时轮询。

</details>

<details>
<summary><b>导入和共享</b></summary>

- 从 `~/.ssh/config`（支持 Include、Host 模式、ProxyJump，以及在预览中勾选后将 LocalForward /
  RemoteForward / DynamicForward 作为端口转发导入）和 PuTTY
  会话导入，并预览将导入哪些内容、跳过哪些内容以及原因。
- 直接从已安装的 MobaXterm、WinSCP 和 XPipe 导入（无需导出文件）：SSH、SFTP、RDP、FTP
  和 FTPS 会话，连同其文件夹、密钥文件和跳转主机（网关、隧道）。绝不会读取密码；Rift 会在首次连接时询问。仅当找到该应用的数据时，才会显示相应的菜单项。
- 将配置文件导出为文件以便共享，可选用密码加密 (Argon2id +
  XChaCha20-Poly1305)，也可选包含已保存的机密。导入时会显示哪些内容会自行运行（启动命令、端口转发、跳转主机、代理转发），并且除非你允许，否则会将其关闭。

</details>

<details>
<summary><b>快速连接、链接、命令面板、快捷键</b></summary>

- 命令面板（所有预设中均为 Ctrl+Shift+P）：对连接、宏、标签页和窗格操作、设置页面、导入/导出、主题和语言进行模糊搜索。输入 `user@host` 会提供连接选项。
- 快速连接：在侧边栏搜索框上方的输入框中输入 `user@host:port` (Ctrl+Shift+N)，然后按 Enter。主机密钥检查和提示与已保存的连接相同；标签页会提供“另存为连接”。会保留最近 10 个目标（不含机密）。
- `ssh://` 链接：可选，默认关闭（“设置”>“连接”）。链接绝不会自行连接，而是先询问，并提供匹配的已保存连接。正在运行的 Rift 会接收该链接。
- 快捷键预设：Windows Terminal（默认）、MobaXterm、Royal TS、PuTTY 和 tmux（Ctrl+B 前缀，如 `ctrl-b c` 这样的序列）。每个预设设置了什么以及这些值的来源：[docs/presets.md](docs/presets.md)。
- 每个快捷键都可以更改或取消绑定；你的更改保留在预设之上。冲突会显示出来，更改过的绑定可以逐个重置。
- 快捷键（操作和宏）可以输入（`ctrl-alt-d`），也可用输入框旁的键盘按钮录制：按下按键，一秒内再按第二个键即构成序列。在你的布局上会输入字符的 Ctrl+Alt 快捷键（AltGr，例如在德语键盘上 `ctrl-alt-q` 是 `@`）会收到警告，因为在终端中字符优先。

<img src="docs/animations/keymap.gif" width="100%" alt="“设置”>“键盘”：快捷键预设从 Windows Terminal 切换到 MobaXterm 再切换到 tmux，下方的绑定随之变化">

</details>

<details>
<summary><b>外观、配置文件和设置</b></summary>

- 浅色、深色或跟随 Windows。强调色：Rift 紫或你自己的颜色。
- 窗口背景：云母、亚克力、纯色，或你选择的图片（PNG、JPEG、WebP），带模糊和变暗滑块。Rift 会在其配置文件夹中保留图片的副本。
- Windows 11 风格的菜单和弹出窗口，支持键盘导航和快捷键提示。数字遵循界面语言（德语为 `1,5`，英语为 `1.5`）。
- 配置文件：相互独立的文件夹、身份和连接集合，例如工作和家庭。可从侧边栏切换；在“设置”>“配置文件”中创建、重命名、复制和删除。
- 设置页面：外观、终端、本地 Shell、连接、小组件、身份、键盘、宏、配置文件、存储、更新、关于。搜索框可以找到任何设置，每个页面都可以一键重置。
- 新连接的默认值（端口、用户、保持连接）、连接超时、有打开的会话时的关闭确认。
- 配置文件夹：`%APPDATA%\Rift`、你选择的任意文件夹（Rift 会移动文件），或便携模式。
- **十种语言**：英语、德语、西班牙语、法语、巴西葡萄牙语、俄语、中文（简体和繁体）、日语和韩语，跟随 Windows 显示语言或手动设置。除英语和德语外，其余均为尚未经母语者检查的 AI 翻译。

<img src="docs/animations/background.gif" width="100%" alt="“设置”：窗口背景从“纯色”切换为“图片”，移动模糊和变暗滑块，然后显示新背景上的终端">

</details>

<details>
<summary><b>欢迎页面</b></summary>

- 首次启动时：选择你之前使用的工具（Windows Terminal / OpenSSH、MobaXterm、Royal TS、PuTTY、XPipe、tmux），Rift 会据此设置快捷键、复制和粘贴、光标和响铃，并提供导入其连接的选项。
- 自定义语言、主题、强调色、字体和字号并实时预览，勾选 `%USERPROFILE%\.ssh` 和正在运行的
  SSH 代理中已有的密钥，将其变为身份，选择配置文件夹。
- 只询问一次 Shell 集成（预先选中“自动”，并说明其作用以及它会向会话发送一个小脚本）。
- 所有选项均已预先选好：按 Enter 应用，按 Esc 跳过。可在“设置”>“关于”中重新打开。

</details>

## 默认快捷键

Windows Terminal 预设。默认设置绝不会从 Shell 手中夺走单纯的 Ctrl+字母键。所有绑定都可以在“设置”>“键盘”中更改。

| 操作 | 按键 |
|---|---|
| 命令面板 | Ctrl+Shift+P |
| 快速连接 | Ctrl+Shift+N |
| 新建标签页 / 复制标签页 | Ctrl+Shift+T / Ctrl+Shift+D |
| 新建本地 Shell 标签页 | Ctrl+Shift+L |
| 关闭窗格 | Ctrl+Shift+W |
| 下一个 / 上一个标签页 | Ctrl+Tab / Ctrl+Shift+Tab |
| 转到标签页 1 到 8 | Ctrl+Alt+1 到 8 |
| 向右 / 向下拆分 | Alt+Shift++ / Alt+Shift+- |
| 在窗格之间移动焦点 | Alt+方向键 |
| 调整窗格大小 | Alt+Shift+方向键 |
| 最大化 / 还原窗格 | Ctrl+Shift+Z |
| 文件面板 | Ctrl+Shift+E |
| 复制 / 粘贴 | Ctrl+Shift+C / Ctrl+Shift+V |
| 搜索 | Ctrl+Shift+F |
| 运行宏 | Ctrl+Shift+M |
| 上一条 / 下一条命令（Shell 集成） | Ctrl+上 / Ctrl+下 |
| 命令历史记录 | Ctrl+Shift+R |
| 放大 / 缩小 / 重置 | Ctrl++ / Ctrl+- / Ctrl+0 |
| 向上 / 向下滚动一页 | Ctrl+Shift+PageUp / PageDown |
| 全屏 | F11 |
| 设置 | Ctrl+, |

在侧边栏中：Enter 打开，Shift+Enter 在拆分中打开，F2 编辑，Del 删除，Alt+上/下方向键移动。在 RDP 标签页中，Ctrl+Alt+Home 将键盘交还给 Rift。

## 安全模型

- **机密绝不会写入磁盘或日志。** 密码、密钥密码短语和导入的私钥保存在
  Windows 凭据管理器中（DPAPI，绑定到你的 Windows 用户）。配置文件中不含机密，因此泄露的配置只会暴露主机名。配置文件以原子方式写入。
- **严格检查主机密钥**，依据是 `%USERPROFILE%\.ssh\known_hosts`（与 OpenSSH 共用，包括哈希条目、`@revoked` 和 `[host]:port`）。未知主机会显示指纹，并在信任前询问。更改过的密钥（密钥类型更改也算）或已吊销的密钥会在身份验证之前阻止连接，显示旧指纹和新指纹，并且不写入任何内容。没有“全部接受”的选项。RDP 服务器证书以同样的方式检查；FTPS 证书可以固定。
- **可选的 Windows Hello 锁定。** 在闲置 N 分钟、Windows 锁定或睡眠后，已保存的密码和密钥需要再次进行 Windows Hello（面部、指纹或
  PIN）验证。默认关闭。它可防范坐在你已解锁电脑前的人，但不能防范以你的身份运行的恶意软件。
- **默认拒绝网络路径上的密钥文件。** 打开共享或网络驱动器上的密钥可能会把你的 Windows 凭据发送给该服务器；有一项设置可允许受信任的共享。
- **已解锁的密钥默认保持锁定。** “记住已解锁的密钥”需要主动开启；开启后，解密的密钥只保存在内存中，直到 Rift 退出，关闭该选项时会将其丢弃。
- **导入的内容绝不会自行运行。** 共享的配置文件和导入会显示启动命令、端口转发、跳转主机和代理转发，并且除非你允许，否则会将其关闭；代理转发绝不会因导入而开启。
- **损坏的配置绝不会被悄悄覆盖。** 手动编辑过或被截断的文件会被重命名为
  `*.bad-<timestamp>`，应用启动时会显示错误横幅。
- **签名的更新。** Rift 通过 HTTPS 检查 GitHub Releases（可以关闭）。每个版本都附带安装程序，以及一个小清单 `rift-release <version> <sha256 of installer>`，该清单使用
  ed25519 密钥签名（`ssh-keygen -Y sign`，命名空间 `rift-release`）。公钥内置于二进制文件中。Rift 会验证签名和哈希，要求版本严格更新（不允许降级），否则不会运行任何内容。你可以自己用 `ssh-keygen -Y verify` 验证下载的文件；公钥是
  `src/update.rs` 中的 `RELEASE_PUBKEY`。启用“自动安装更新”（默认开启，仅在检查开启时有效）后，新版本会在后台下载并验证到 `%LOCALAPPDATA%\Rift\updates`，随后通知会提供“立即重启”，否则会在你关闭 Rift 时静默安装。在安装程序运行之前，Rift 会锁定该文件并再次检查签名和哈希，因此磁盘上被替换的文件绝不会运行。关闭该开关后，通知会改为提供一键安装。在“立即重启”或“安装并重启”之后，Rift 会自行重启，绝不使用管理员权限。
- **Shell 集成只键入固定的脚本。** 在“自动”模式下，Rift 只向 SSH 终端会话（绝不会向 SFTP、FTP 或 RDP）发送来自二进制文件的一行固定内容（不插入用户数据或服务器输出），且仅在登录 Shell 报告自己是 bash、zsh 或 fish 之后，设置了启动命令时绝不发送，Shell 已经发送 OSC 133 标记时也绝不发送。你在最初那一刻键入的内容会保存在内存中（最多 64 KiB，绝不记录日志），并在 Shell
  就绪后原样跟进，因此不会与脚本混在一起。如果这样行不通，你的输入会在几秒后不经设置直接发出；按 Ctrl+C 可跳过等待。要求输入密码或其他任何内容的登录不会收到脚本。如果设置失败后屏幕上没有显示提示符，则只发送你输入的第一行，且不按 Enter，Rift 会对此给出提示。其他用户的 Shell（`sudo su -`、`sudo -i`、`su - user`）也会收到脚本，但仅在看起来像 Shell 提示符的空行上发送，绝不会在询问密码时发送。在此之前你键入的内容（包括密码）会直接发送到服务器，既不保留也不记录日志。该 Shell 有自己的 nonce，你退出后即失效；这类命令中只有 root 的命令会进入历史记录。不会在服务器上写入任何内容。“自动”是默认值；你可以在欢迎页面、设置中以及按连接将其关闭。通过它看到的命令行会保存在内存中供历史记录选择器使用，绝不记录日志。该片段带有每个会话随机的 nonce；报告的命令行和历史记录条目需要它，因此服务器输出或嵌套的 Shell 无法向历史记录中植入命令。（因此 4.4 之前的 bash 没有历史记录。）历史记录条目为单行，不含控制字符或不可见的双向字符，并通过括号粘贴方式插入。除非你开启，否则 Windows 通知中不包含命令。
- 发布签名密钥保存在维护者的电脑上，绝不会放入仓库或 CI。

## 隐私

Rift 不收集任何数据，也没有帐户。除了你自己的连接之外，唯一的网络访问是针对 GitHub Releases 的更新检查，可以在“设置”中关闭。

## 性能

Windows 11 上的发布版本，中位数：

| | |
|---|---|
| 冷启动到首帧，20 个文件夹中有 500 个连接 | **~260 ms**（Rift 自己的代码：~11 ms） |
| 50 ms 延迟下的密钥登录，直到 Shell 就绪 | **~435 ms**（Windows 版 OpenSSH：~540 ms） |
| 50 ms 延迟下的密码登录 | **~370 ms** |
| IPv6 地址无响应的主机 | **~265 ms**，而不是 2 秒超时 |
| 回显往返，从按键到屏幕缓冲区 | **~66 µs**，按键绝不会等待终端 |
| 输出吞吐量 | **~100 MiB/s**，在 UI 线程之外解析，随下一帧绘制 |
| 5 个会话打开时空闲 | 一个 CPU 核心的 **~0.5 %**，**~25 MB** 专用内存 |
| 安装程序 | **9 MiB**，一个 exe，无需安装运行时 |

做法：启动路径上没有慢速操作，标签页在连接的同一次单击中打开，针对 IPv6/IPv4 使用
Happy Eyeballs (RFC 8305)，终端和 Shell 请求一起发送，RSA 无需等待服务器的算法列表，密钥解密在网络线程之外进行，光标只在活动窗口中闪烁。

所有数字及其复现方法：[docs/benchmarks.md](docs/benchmarks.md)。

## 安装

从 [Releases](https://github.com/MinecollYT/rift/releases)
页面下载 `Rift-Setup-<version>.exe` 并运行。它会按用户安装到 `%LOCALAPPDATA%\Programs\Rift`，无需管理员权限（文件夹可以更改）。卸载时会保留你的设置，除非你勾选“删除设置”。

便携模式：在 `rift.exe` 旁边放一个 `rift.portable` 文件，配置就会保存在 exe 旁边。

安装程序尚无 Authenticode 签名，因此首次下载时 SmartScreen 会发出警告。请改为检查发布签名，方法见[安全模型](#安全模型)。

需要 Windows 11 (x64)。

## 常见问题

<details>
<summary><b>我可以从 PuTTY、MobaXterm 或 WinSCP 导入会话吗？</b></summary>

可以：PuTTY、MobaXterm、WinSCP、XPipe 和 `~/.ssh/config`（侧边栏的配置文件菜单或命令面板，“从 ... 导入”）。当欢迎页面找到你之前使用的工具的会话时，会为该工具提供导入。预览会显示将导入哪些内容、跳过哪些内容；密码不会被带入。

</details>

<details>
<summary><b>Rift 会使用我现有的 <code>known_hosts</code> 和密钥吗？</b></summary>

会。主机密钥会从 `%USERPROFILE%\.ssh\known_hosts` 读取并写入其中，这与 OpenSSH
使用的是同一个文件。密钥文件原地使用（只存储路径），Windows OpenSSH 代理和 Pageant
可作为身份使用。

</details>

<details>
<summary><b>我的配置在哪里，可以同步吗？</b></summary>

默认位于 `%APPDATA%\Rift`，也可以是你在“设置”>“存储”中选择的任意文件夹，或在便携模式下位于
exe 旁边。这些文件不含机密，因此同步文件夹没有问题；机密保留在每台电脑的凭据管理器中。

</details>

<details>
<summary><b>我可以在工作中使用 Rift 吗？</b></summary>

参见[许可证](#许可证)。Rift 仅限个人使用。在工作中或公司内使用需要与作者另行签订书面协议。

</details>

## 状态和已知限制

Rift 还很年轻。自动化测试涵盖：配置处理、主机密钥逻辑、针对进程内服务器的 SSH 客户端、针对本地测试服务器的 SFTP 和 FTP/FTPS、终端模拟和命令块、导入、配置文件共享、签名更新验证。需主动开启的集成测试会在 Docker 中针对真实的 OpenSSH、vsftpd、xrdp 和 puttygen 运行 SSH、SFTP、FTP/FTPS、RDP、密钥和导入路径，并在真实的 bash、zsh 和 fish 中测试
Shell 集成。每个视图都经过三轮截图审查（英语和德语，浅色和深色）。

限制：

- 仅支持 Windows 11 x64。没有 Authenticode 签名（SmartScreen 警告）。
- 2026-12-13 添加的大部分功能（面板、快速连接、窗口、本地 Shell、文件面板、SFTP
  标签页、密钥管理器、工具、日志、突出显示、代理转发、Windows Hello、RDP、停靠、Shell 集成），以及侧边栏拖放排序和删除后的“撤消”（2026-12-14），其逻辑已有自动化测试，但尚未针对真实服务器手动逐项点击测试。
- RDP：尚未针对启用 NLA 的 Windows 主机进行手动测试。不支持音频、驱动器重定向、RD
  网关或 Kerberos；仅支持文本剪贴板。针对 xrdp（无 NLA）时，错误的密码会停留在 xrdp 自己的登录界面，因此 Rift 无法将其显示为身份验证错误（使用 Windows 和 NLA 时则可以）。
- Shell 集成：缩小窗口导致带标记的单元格被截断时，命令的标记会被丢弃。bash 不会报告命令行本身，因此 Rift 从屏幕上读取；如果服务器上的区域设置不正确，折行的行可能会被截断。
- 文件面板：暂不支持文件夹的上传或下载。
- 指向同一服务器的拆分窗格和标签页各自打开自己的 SSH 连接。
- 从 Royal TS 和 mRemoteNG 导入：暂不支持（它们需要导出文件）。没有云同步（有意为之）。
- `cargo audit` 未报告任何漏洞。它只对传递依赖的 crate 发出警告：已无人维护的
  `atomic-polyfill`、`instant`、`paste`、`pin-utils`、`rustls-pemfile`、`ttf-parser`、`zbus_names`、`zvariant`、`zvariant_derive`（主要通过 GPUI），以及 `heapless` 0.7 的不健全（unsound）提示（通过 IronRDP 的智能卡支持）。

## 从源码构建

你需要 Windows 11、稳定版 Rust 工具链（rustup 会根据 `rust-toolchain.toml` 选择）以及带有 Windows SDK 的 MSVC 生成工具。仅供个人使用的构建是允许的。分发构建或修改后的版本是不允许的（参见[许可证](#许可证)）。

```
cargo build --release
cargo test
```

用于试用的测试服务器：

- `cargo run --example echo_server` 在端口 2222 上启动本地 SSH 测试服务器（密码 `test`）。
- `cargo run --example demo_server` 是截图背后的服务器：它监听 127.0.0.2
  到 127.0.0.5 的端口 22，接受任何用户使用密码 `test` 或任何密钥，用带有 Shell 集成标记的内容回应少数命令（`fastfetch`、`htop`、`df -h`、`git pull` 等），为服务器小组件提供数据，并通过 SFTP 提供一个小型的虚拟 Web 根目录。
- `scripts/audit-tour.ps1 -Out <folder> -Readme` 会在隔离的便携配置中使用演示配置文件重新生成 README 截图（仅限开发的 `audit-tour` 功能，绝不会进入发布版本）。使用
  `-Lang de` 时，它会生成用于 `docs/screenshots/de/` 的德语图片。不带
  `-Readme` 时，它会截取每个视图以便进行目视检查。
- `scripts/docker-tests.ps1` 在 Docker 中针对真实的 OpenSSH、vsftpd、xrdp 和
  puttygen 运行集成测试（需主动开启，需要 Docker，约 1 分钟；结束后会删除其容器）。

## 致谢

基于 [GPUI](https://www.gpui.rs/)、[gpui-component](https://github.com/longbridge/gpui-kit)、[russh](https://github.com/warp-tech/russh)、[alacritty_terminal](https://github.com/alacritty/alacritty)、[IronRDP](https://github.com/Devolutions/IronRDP) 以及许多其他开源 crate 构建。许可证和来源：[THIRD_PARTY.md](THIRD_PARTY.md)；安装程序会将每份许可证文本添加为
`THIRD_PARTY_LICENSES.txt`；“设置”>“关于”会打开许可证文件。Rift 不复制来自 GPL 或 AGPL 项目的任何代码。外观的灵感来自
[Arke](https://github.com/Koimsurai/Arke)，并从零开始重新构建。

## 许可证

[PolyForm Strict 1.0.0](LICENSE)：仅限个人使用。你不得更改或再分发代码或程序。保留所有其他权利。商业使用只能通过另行签订的书面协议进行；请通过 [GitHub](https://github.com/MinecollYT) 联系作者。

## AI 免责声明

Rift 由 Claude 制作，但由普通人类测试 :)
