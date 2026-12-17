<p align="center"><img src="docs/icons/final/rift.svg" width="96" alt="Rift 標誌"></p>

<h1 align="center">Rift</h1>

<p align="center"><b>適用於 Windows 11 的原生連線管理員：SSH、SFTP、FTP/FTPS、RDP 和本機殼層。</b><br>
GPU 繪製，以 Rust 撰寫。單一小型 exe，沒有 Electron，沒有雲端。</p>

<p align="center">
  <a href="https://github.com/MinecollYT/rift/releases"><img src="https://img.shields.io/github/v/release/MinecollYT/rift?label=release&color=7c3aed" alt="最新版本"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-7c3aed" alt="Windows 11 x64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-PolyForm%20Strict%201.0.0-7c3aed" alt="授權：PolyForm Strict 1.0.0"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.ru.md">Русский</a> · <a href="README.zh-CN.md">简体中文</a> · <b>繁體中文</b> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/hero-light.png">
  <img src="docs/screenshots/hero.png" alt="Rift 主視窗：側邊欄中的連線資料夾，下方是伺服器小工具，三個索引標籤，使用中的索引標籤分割成顯示 fastfetch 的 SSH 終端機，以及同一台伺服器的 SFTP 檔案面板">
</picture>

<div align="center">

### 下載

**[最新版本的 Rift-Setup.exe](https://github.com/MinecollYT/rift/releases/latest)** · Windows 11 x64 · 依使用者安裝，不需要系統管理員權限

</div>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>~260 ms</h3>冷啟動到第一個畫面<br><sub>含 20 個資料夾中的 500 個連線</sub></td>
    <td align="center" width="25%"><h3>~435 ms</h3>50 ms 延遲下的金鑰登入<br><sub>Windows 版 OpenSSH：~540 ms</sub></td>
    <td align="center" width="25%"><h3>0</h3>設定檔中的機密資料<br><sub>僅使用 Windows 認證管理員</sub></td>
    <td align="center" width="25%"><h3>0</h3>遙測、帳戶<br>或雲端<br><sub>只有更新檢查，可以關閉</sub></td>
  </tr>
</table>

## 為什麼選擇 Rift

- **一個視窗，通往每台機器的所有途徑。** SSH 終端機、SFTP 和 FTP 檔案面板、RDP
  桌面、本機殼層和小型網路工具，並排顯示在索引標籤和分割窗格中。
- **速度快，而且可以量測。** 在有 500 個連線時，約 260 ms 就能顯示第一個畫面；在 50 ms 延遲下，金鑰登入比 OpenSSH 快約 100 ms。請參閱[效能](#效能)。
- **機密資料存放在 Windows 存放它們的地方。** 密碼、密碼片語和匯入的金鑰都存放在
  Windows 認證管理員中。設定檔只包含主機名稱，不含認證。
- **對主機金鑰很嚴格。** 未知的金鑰會在您信任之前先顯示，已變更的金鑰會封鎖連線。沒有可以關閉這項檢查的開關。
- **適合您已經熟悉的工具。** 可從 `~/.ssh/config`、PuTTY、MobaXterm、WinSCP 和
  XPipe 匯入，並可從 Windows 終端機、MobaXterm、Royal TS、PuTTY 或 tmux 的快速鍵預設集開始。

## 功能

<table>
  <tr>
    <td width="50%" valign="top"><a href="docs/animations/connect-hostkey.gif"><img src="docs/screenshots/connect.png" alt="開啟 web-01：未知主機金鑰對話方塊顯示 127.0.0.2:22 的 SHA256 指紋，按鈕為「取消」和「信任並連線」"></a><br><b>連線</b><br>索引標籤在同一次點擊中開啟；未知的主機金鑰會先顯示其指紋。<a href="docs/animations/connect-hostkey.gif">觀看動畫</a>。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/connection-editor.png" alt="web-02 的連線編輯器：通訊協定 SSH 與簡短提示、主機、連接埠、已儲存的身分識別、資料夾、色彩標籤和圖示、跳板主機 bastion，以及本機連接埠轉送 8080 到 127.0.0.1:80"><br><b>連線編輯器</b><br>SSH、SFTP、FTP、FTPS 和 RDP，支援跳板主機和連接埠轉送。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-gutter.png" alt="終端機中每個命令左側都有彩色長條：ls、git pull、uptime 和 df 為綠色，失敗並顯示 Permission denied 的 cat /etc/shadow 為紅色"><br><b>命令區塊</b><br>成功為綠色長條，失敗的命令為紅色；將滑鼠停在上面會顯示結束代碼和時間長度。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-sticky.png" alt="捲動到 journalctl 的長輸出中，命令列仍固定在頂端，右側顯示 Exit 0"><br><b>固定的命令標頭</b><br>捲動瀏覽命令輸出時，命令會一直顯示在最上方。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-history.png" alt="終端機上方的命令歷程記錄選擇器，列出 journalctl -u nginx -n 80、df -h、uptime、cat /etc/shadow、git pull 和 ls -la，提示為「Enter：插入到提示字元。Shift+Enter：執行。」"><br><b>命令歷程記錄</b><br>Ctrl+Shift+R 會列出過去的命令；Enter 插入，Shift+Enter 執行。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/file-permissions-light.png" alt="淺色主題：shop files 連線在 /var/www/shop 中的 SFTP 索引標籤，有大小、修改日期、權限、擁有者和群組欄，以及 deploy.sh 的權限對話方塊，含八進位 750、讀取/寫入/執行核取方塊，以及擁有者和群組下拉式清單"><br><b>檔案面板</b><br>SFTP、FTP 和 FTPS，位於終端機旁或在自己的索引標籤中。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/rdp.png" alt="office-pc 的 RDP 索引標籤，要求輸入使用者名稱和密碼，按鈕為「取消」和「連線」"><br><b>遠端桌面</b><br>Rift 自己的 RDP 用戶端；伺服器憑證的檢查方式與主機金鑰相同。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/docking.png" alt="web-01 終端機窗格正被拖曳到檔案面板上；目標窗格的右半部以醒目提示標示為放置區"><br><b>停駐</b><br>將索引標籤和窗格放到窗格的任一側，或放進它們自己的視窗。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/key-manager.png" alt="設定 > 身分識別：deploy key 身分識別，以及 SSH 金鑰清單，其中一把金鑰已展開：類型、註解、SHA256 和 MD5 指紋、檔案、randomart，以及用於複製、儲存為 RFC 4716 或 PuTTY、變更密碼片語或註解、加入代理程式和複製到伺服器的按鈕"><br><b>金鑰管理員</b><br>每把金鑰都有指紋和 randomart；可產生、轉換，以及複製到伺服器。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/macro-confirm.png" alt="確認對話方塊「要執行『Restart nginx』嗎？」，輸入到 web-01 和 web-02，顯示兩行，每行結尾都有 Enter 符號，按鈕為「取消」和「執行」"><br><b>巨集</b><br>儲存的命令可用於一個或多個工作階段，並在執行前完整顯示。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/settings-widgets.png" alt="設定 > 小工具：CPU 2 秒、RAM 10 秒、磁碟 1 分鐘、負載 10 秒、網路 2 秒、運作時間 1 分鐘和系統 5 分鐘，每項都有位置（側邊欄或狀態列）、開關和重新排序的箭頭"><br><b>伺服器小工具</b><br>CPU、RAM、磁碟、網路等，透過已開啟的 SSH 連線讀取。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/import-preview.png" alt="從 MobaXterm 匯入的預覽：四個工作階段（SSH、RDP、FTP 和 Work / Lab 中的一個）將被匯入，一個 VNC 工作階段因 Rift 不支援 VNC 而被略過；不會匯入儲存的密碼"><br><b>匯入</b><br>從 ssh config、PuTTY、MobaXterm、WinSCP 和 XPipe 匯入，並提供預覽。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/command-palette.png" alt="主視窗上方的命令選擇區，列出每個已儲存連線的「連線」項目及其主機，以及「在右側分割窗格中連線」項目"><br><b>命令選擇區</b><br>對連線、巨集、索引標籤動作和設定進行模糊搜尋。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/welcome.png" alt="歡迎頁面的「自訂」檢視：您之前使用哪個應用程式（Windows 終端機）、從 ~/.ssh/config 匯入連線、語言、主題、輔色、終端機字型和字型大小，並有即時預覽"><br><b>歡迎頁面</b><br>選擇您之前使用的工具，Rift 就會比照它的快速鍵與複製貼上方式。</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-port-check.png" alt="工具索引標籤，對 127.0.0.2 檢查 22、80、443、3306、5432 和 8080 連接埠：22 開啟（ssh），其餘關閉"><br><b>連接埠檢查</b><br>清單和範圍，開啟、關閉和被篩選，並附服務名稱。</td>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-passphrase.png" alt="密碼片語模式的密碼產生器：六個首字母大寫的單字加一個數字，約 68 位元的熵"><br><b>密碼與密碼片語產生器</b><br>剪貼簿會在 30 秒後再次清除（可設定）。</td>
  </tr>
</table>

- **連線**：SSH、SFTP、FTP、FTPS 和 RDP，放在資料夾中，有色彩標籤和圖示，可依名稱或以拖放排序，支援串接的跳板主機，以及本機、遠端和 SOCKS5 連接埠轉送。
- **終端機**：索引標籤和分割窗格、全彩、捲動緩衝區搜尋、醒目提示規則、工作階段記錄，以及本機殼層（PowerShell、cmd、WSL）。
- **殼層整合**：透過 OSC 133 的命令區塊、在提示字元之間跳轉、長時間命令完成時的通知。
- **檔案**：SFTP、FTP 和 FTPS 面板，附傳輸佇列、安全上傳、權限、用您自己的編輯器編輯，以及跟隨殼層的資料夾。
- **遠端桌面**：支援 TLS 和 NLA 的 RDP、符合索引標籤大小、完整鍵盤、雙向文字剪貼簿。
- **停駐與視窗**：任何內容都可放在任何窗格，拖曳即可分割或合併，可分離成獨立視窗。
- **工具**：連接埠檢查、TCP 和 ICMP Ping、DNS 查詢、密碼與密碼片語產生器。
- **金鑰與身分識別**：可重複使用的登入、PuTTYgen 風格的金鑰管理員、`.ppk` 轉換、
  `ssh-copy-id`、Windows OpenSSH 代理程式或 Pageant、需主動啟用的代理程式轉送。
- **巨集**：依連線、資料夾或全域，支援預留位置和選用的確認步驟。
- **伺服器小工具**：側邊欄或狀態列中的 Linux 伺服器統計資料，不需要在伺服器上安裝任何東西。
- **匯入與分享**：從 ssh config、PuTTY、MobaXterm、WinSCP 和 XPipe 匯入；設定檔匯出，可選擇加密。
- **快速連線與快速鍵**：從欄位或選擇區輸入 `user@host`、需主動啟用的 `ssh://` 連結、五種快速鍵預設集、每個按鍵都可重新繫結。
- **外觀與設定**：淺色、深色、輔色、Mica、壓克力或圖片背景、設定檔、可攜式模式、十種介面語言。

[所有功能詳解](#所有功能) · [預設快速鍵](#預設快速鍵) · [安全性模型](#安全性模型)

## 所有功能

按一下區域即可展開。

<details>
<summary><b>連線與通訊協定</b></summary>

- 連線類型：**SSH**（終端機）、**SFTP**（僅檔案面板）、**FTP**、**FTPS**（明確和隱含）和 **RDP**。本機殼層從 + 功能表開啟（請見終端機）。
- 側邊欄有資料夾和子資料夾、色彩標籤（9 種顏色），以及會隨輸入即時篩選並保留每個相符項目資料夾路徑的搜尋方塊。
- 可依名稱排序，或依您自己的順序：將連線和資料夾拖曳到資料夾的上方、下方或其中（Alt+上/下、右鍵功能表中的「移至資料夾...」），並可在通知中復原。這個順序會隨設定檔匯出一起帶走。
- 刪除連線或資料夾時會顯示帶有「復原」的通知：項目會以所有設定回到原來的位置，資料夾會帶回其內容，儲存的密碼和密碼片語會保留到通知消失為止。
- 連線和資料夾的圖示：約 240 個可選（Lucide 符號加上作業系統和服務標誌，如 Debian、Proxmox、Docker 或 PostgreSQL），可用英文和您的介面語言搜尋，並以色彩標籤上色。側邊欄和索引標籤都會顯示它們。
- 按兩下或按 Enter 會在新索引標籤中開啟連線，Shift+Enter 會在目前窗格旁的分割窗格中開啟。對資料夾執行「全部開啟」會將其中每個連線開啟為索引標籤。
- 右鍵功能表：開啟、在右側或下方分割窗格中開啟、編輯（F2）、複製、刪除（Del）、新增連線、新增資料夾、編輯資料夾（名稱和圖示）、變更圖示。刪除資料夾會將其內容上移一層，不會遺失任何連線。
- 連線欄位：名稱、主機、連接埠、認證、資料夾、色彩標籤、圖示、備註、啟動命令（登入後執行）、保持連線間隔、跳板主機、連接埠轉送、代理程式轉送和殼層整合模式。編輯器會為每種通訊協定顯示簡短提示，且只顯示該通訊協定用到的欄位。
- 跳板主機（ProxyJump），也可串接。每一跳都會檢查自己的主機金鑰，並以自己的身分識別登入。已刪除或損壞的跳板主機會顯示附原因的警告圖示。
- 每個連線的連接埠轉送：本機（`-L`）、遠端（`-R`）和動態 SOCKS5（`-D`）。
- 索引標籤在同一次點擊中開啟，並在殼層就緒前顯示「正在連線到 ...」。失敗或中斷的工作階段會顯示原因，並提供「重新連線」、「關閉」和「編輯連線」。
- 側邊欄中可選用的連線狀態圓點（設定 > 連線 > 工具）。

</details>

<details>
<summary><b>終端機</b></summary>

- 任意配置的索引標籤和分割窗格（向右分割、向下分割），可用鍵盤移動焦點和調整窗格大小，複製索引標籤，前往索引標籤 1 到 8。
- 256 色和全彩、寬字元和非 ASCII 文字（變音符號、CJK、表情符號）、
  vim 和 htop 等全螢幕程式、捲動緩衝區、每個窗格的縮放、全螢幕（F11）。
- 搜尋輸出和捲動緩衝區（Ctrl+Shift+F）：大小寫須相符、規則運算式、相符項目計數、所有相符項目都醒目提示。
- Windows 終端機風格的複製與貼上（選取、Ctrl+Shift+C / V，沒有選取時 Ctrl+C 是
  SIGINT，右鍵功能表）或 PuTTY 風格（選取即複製，按右鍵貼上）。
- 字型家族、大小和行高、游標樣式（直線、方塊、底線）和閃爍、捲動緩衝區長度、鈴聲（關閉、閃爍、音效）。
- 醒目提示規則：以您選擇的顏色標示字詞或規則運算式（有錯誤、警告和成功預設值）。僅影響顯示，複製和搜尋看到的是純文字。
- 類似 PuTTY 的工作階段記錄：依連線或針對所有工作階段，從索引標籤的右鍵功能表開始和停止，純文字（移除色彩）或原始格式。Rift 自己的登入提示絕不會寫入記錄，但回顯的輸入會。正在記錄的索引標籤會顯示閃動的紅點（關閉 Windows 動畫時為靜態；分割時也會顯示在窗格標頭上），其工具提示會指出檔案。
- 本機殼層索引標籤：PowerShell 7、Windows PowerShell、cmd、每個 WSL 發行版和您自己的設定檔（程式、引數、啟動資料夾、環境）。Ctrl+Shift+L 會開啟預設的殼層；分割、搜尋、醒目提示和複製/貼上的運作方式與 SSH 索引標籤相同。

</details>

<details>
<summary><b>殼層整合</b></summary>

殼層整合使用 OSC 133，也就是 VS Code、Windows 終端機和 iTerm2 使用的相同標記，並將
輸出轉換成命令區塊：

- 每個命令左側有彩色長條（綠色表示成功，紅色表示錯誤），將滑鼠停在上面會顯示結束代碼和時間長度，按一下長條會選取輸出。
- 捲動瀏覽長輸出時，命令會固定在頂端；按一下即可跳到它。
- Ctrl+上 / Ctrl+下 在提示字元之間跳轉。可從右鍵功能表、選擇區或快速鍵複製命令或其輸出。
- 命令歷程記錄選擇器（Ctrl+Shift+R）：Enter 插入，Shift+Enter 執行。僅保留在記憶體中。
- 失敗命令的修正：在輸入 `gti status` 之後，游標旁會出現一個小小的 `git status`。按 Tab 或按一下即可插入，按 Esc 或繼續輸入則會隱藏；它絕不會自行執行。由您的電腦根據內建規則推算（靈感來自 [thefuck](https://github.com/nvbn/thefuck)），可以關閉。<br>
  <img src="docs/screenshots/command-fix.png" alt="build-01 的終端機：gti pull 因找不到命令而失敗並帶有紅色長條，在新提示字元的游標旁，一個小方塊提供 git pull 並附有 Tab 鍵提示" width="720">
- 當長時間命令（預設 10 秒）在其索引標籤不在檢視中時完成，會發出通知；按一下會讓窗格取得焦點。
- 設定，可全域設定，也可針對每個連線：自動（預設；登入後 Rift 會針對 bash、zsh 和 fish 將一小段單行指令碼傳送到工作階段中；不會在伺服器上寫入任何內容，它也會開啟跟隨資料夾）、關閉，或手動（可複製到 `.bashrc`、`.zshrc`、`config.fish` 的行）。已經會傳送這些標記的殼層（starship、VS Code 設定）不需要任何設定。本機 PowerShell 索引標籤也有此功能，並有自己的開關；不支援 cmd。自動也適用於您在其中以 `sudo su -`、`sudo -i` 或 `su - user` 開啟的其他使用者的殼層。4.4 之前的 bash 不會回報命令何時開始，因此在這樣的殼層中沒有命令歷程記錄、修正建議，也不會在切換使用者後進行設定。

</details>

<details>
<summary><b>檔案：SFTP、FTP 和 FTPS</b></summary>

- SSH 索引標籤的檔案面板（Ctrl+Shift+E）：透過相同登入的 SFTP，位於終端機旁。
- SFTP 連線作為僅檔案的索引標籤：完整的 SSH 登入（金鑰、代理程式、跳板主機、主機金鑰檢查），
  沒有終端機。可用 `sftp://` 快速連線。
- FTPS（明確和隱含）和純 FTP 作為僅檔案的索引標籤。純 FTP 會先警告（每次、每次啟動一次或永不，另有「此連線不再詢問」）。FTPS 憑證可以釘選（寬鬆或嚴格模式）。
- 瀏覽、排序、重新命名、刪除、新增資料夾、拖放上傳、下載、附進度和取消的傳輸佇列。上傳會先寫入 `.rift-part` 檔案，因此失敗的上傳絕不會損毀舊檔案。
- 權限對話方塊（八進位或核取方塊、setuid/setgid/sticky，資料夾也可遞迴），附擁有者和群組（SFTP），另有擁有者、群組和權限欄。FTP 使用 `SITE CHMOD`。遞迴變更絕不會跟隨期間被換進來的連結。
- 工具列提供常用動作；窗格太窄時，它們會移入溢位功能表。
- 在您的編輯器中開啟遠端檔案：儲存時 Rift 會重新上傳，若伺服器上的複本已變更，會先詢問。只有純文字類型會以預設應用程式開啟，其他一律以記事本開啟。
- 跟隨資料夾：面板會跟隨殼層目前的資料夾（OSC 7，可在工具列切換；Rift 會顯示要加入殼層的那一行，殼層整合設為自動時則會自行設定）。

</details>

<details>
<summary><b>遠端桌面（RDP）</b></summary>

- RDP 連線以索引標籤開啟，使用 Rift 自己的用戶端（IronRDP）：TLS 和 NLA/CredSSP，使用者、密碼和網域來自身分識別或自訂認證，符合索引標籤大小（遠端桌面隨索引標籤大小變化）或固定大小。
- 伺服器憑證的檢查方式與 SSH 主機金鑰相同：未知的會連同指紋一併詢問，已變更的會被封鎖。
- 遠端桌面取得焦點時，鍵盤（包括 Windows 鍵和 AltGr）和滑鼠會傳送到遠端桌面；
  Ctrl+Alt+Home 會將鍵盤交還給 Rift，Ctrl+Alt+Del 是一個按鈕。雙向文字剪貼簿。

</details>

<details>
<summary><b>停駐與視窗</b></summary>

- 任何內容都可放在任何窗格：SSH 和本機終端機、RDP 桌面、SFTP/FTP 檔案面板、工具和設定，各自在自己的窗格中，有各自的標題。可將其中任何一個在分割窗格中開啟（側邊欄功能表、選擇區、+ 下拉式清單）。
- 拖曳索引標籤，或以標頭拖曳窗格，放到另一個窗格上，放在其一側（在那裡分割）或中央（放在它旁邊）。將窗格放到索引標籤列上會成為自己的索引標籤，放到另一個索引標籤上則會併入該索引標籤。拖曳分隔線可調整大小（按兩下：50/50），在索引標籤內最大化窗格（Ctrl+Shift+Z），從選擇區交換窗格。工作階段在移動期間會持續執行。
- 分離視窗：將索引標籤或窗格拖出視窗成為自己的視窗，或拖到另一個 Rift
  視窗上（右鍵功能表和選擇區中也可操作）。終端機和 RDP 可在視窗之間移動；檔案面板、工具和設定則留在其視窗中。

</details>

<details>
<summary><b>工具</b></summary>

- 工具索引標籤：連接埠檢查（清單和範圍，並提醒只掃描您自己的主機）、TCP 和 ICMP
  Ping、DNS 查詢、密碼產生器和密碼片語產生器（EFF 單字表）。
- 複製的密碼會在設定的時間後從剪貼簿移除（預設 30 秒，0 = 永不）。

</details>

<details>
<summary><b>金鑰與身分識別</b></summary>

- 身分識別是可重複使用的登入：使用者名稱加上密碼、私密金鑰或 SSH 代理程式。連線可挑選一個，或使用自己的使用者名稱和登入方式。空白的使用者名稱會在連線時詢問。
- 密碼：儲存在 Windows 認證管理員中，或每次連線時詢問。
- 金鑰：匯入檔案、貼上金鑰（OpenSSH 或 PEM）、產生一把，或指向磁碟上的金鑰檔案（只儲存路徑）。可選擇儲存密碼片語。一鍵複製公開金鑰。
- 類似 PuTTYgen 的金鑰管理員（設定 > 身分識別）：`~/.ssh` 中、身分識別中和代理程式中的每把金鑰，附類型、位元數、SHA256/MD5 指紋和 randomart。可產生 Ed25519、ECDSA 或 RSA
  金鑰、變更密碼片語或註解、加入代理程式、建立身分識別。
- 轉換：PuTTY `.ppk`（v2、v3）與 OpenSSH 互轉、PEM/PKCS#8 轉 OpenSSH、公開金鑰轉為 OpenSSH
  或 RFC 4716。PuTTY 匯入會視需要轉換 `.ppk` 金鑰。
- 透過已開啟的索引標籤將公開金鑰複製到伺服器（類似 `ssh-copy-id`），不會重複。
- SSH 代理程式：Windows OpenSSH 代理程式或 Pageant，可選擇限制為一把公開金鑰。
- 代理程式轉送（`ssh -A`）：依連線設定，預設關閉，僅轉送到目標（絕不轉送到跳板主機）。連線期間，該伺服器上的 root 可以使用您的金鑰；編輯器會顯示警告。設定檔和 ssh config 匯入絕不會將其開啟。
- 可選用的「記住已解鎖的金鑰」：解鎖過一次的金鑰會以解密狀態留在記憶體中，直到 Rift 關閉，因此之後連線不必再輸入密碼片語。預設關閉，絕不寫入磁碟。

</details>

<details>
<summary><b>巨集</b></summary>

- 依連線、依資料夾或全域儲存的命令，可從索引標籤列、右鍵功能表、選擇區、Ctrl+Shift+M 或其專屬快速鍵輸入到工作階段中。
- 預留位置（`{host}`、`{user}`、`{input:...}`），可選擇一次傳送到多個工作階段。
- 每個巨集的「執行前詢問」：顯示將輸入的確切文字，將 Enter、結尾空格和隱藏字元顯示出來，並顯示目標工作階段，然後等待「執行」。含有控制字元的巨集一律會詢問。

</details>

<details>
<summary><b>伺服器小工具</b></summary>

- 使用中索引標籤所屬伺服器的 CPU（含歷程）、RAM 和交換空間、負載、磁碟、網路、運作時間和作業系統，另有您自己的命令小工具，顯示在側邊欄或狀態列中。
- 透過已開啟的 SSH 連線讀取，不需要在伺服器上安裝任何東西。僅適用於 Linux 伺服器。
- 每個內建小工具都有自己的重新整理間隔（1 秒到 5 分鐘）；到期的值共用每個週期的一個命令。只會輪詢使用中索引標籤的伺服器，且僅在 Rift 未最小化時進行。

</details>

<details>
<summary><b>匯入與分享</b></summary>

- 從 `~/.ssh/config` 匯入（支援 Include、Host 模式、ProxyJump，以及在預覽中勾選時，將 LocalForward /
  RemoteForward / DynamicForward 作為連接埠轉送）以及從 PuTTY
  工作階段匯入，並預覽會匯入什麼、會略過什麼以及原因。
- 直接從已安裝的 MobaXterm、WinSCP 和 XPipe 匯入（不需要匯出檔）：SSH、SFTP、RDP、FTP
  和 FTPS 工作階段及其資料夾、金鑰檔案和跳板主機（閘道、通道）。絕不會讀取密碼；Rift 會在第一次連線時詢問。只有在找到該應用程式的資料時，才會顯示這些功能表項目。
- 將設定檔匯出到檔案以便分享，可選擇以密碼加密（Argon2id + XChaCha20-Poly1305），也可選擇包含儲存的機密資料。匯入時會顯示哪些內容會自行執行（啟動命令、連接埠轉送、跳板主機、代理程式轉送），並在您未允許時將其關閉。

</details>

<details>
<summary><b>快速連線、連結、命令選擇區、快速鍵</b></summary>

- 命令選擇區（每個預設集中都是 Ctrl+Shift+P）：對連線、巨集、索引標籤和窗格動作、設定頁面、匯入/匯出、主題和語言進行模糊搜尋。輸入 `user@host` 會提供連線。
- 快速連線：在側邊欄搜尋上方的欄位中輸入 `user@host:port`（Ctrl+Shift+N），然後按 Enter。主機金鑰檢查和提示與已儲存的連線相同；索引標籤會提供「儲存為連線」。會保留最近 10 個目標（不含機密資料）。
- `ssh://` 連結：選用，預設關閉（設定 > 連線）。連結絕不會自行連線，它會先詢問，並提供相符的已儲存連線。執行中的 Rift 會接收該連結。
- 快速鍵預設集：Windows 終端機（預設）、MobaXterm、Royal TS、PuTTY 和 tmux（前置鍵 Ctrl+B，按鍵序列如 `ctrl-b c`）。每個預設集設定了什麼以及數值的來源：
  [docs/presets.md](docs/presets.md)。
- 每個快速鍵都可以變更或取消繫結；您的變更會保留在預設集之上。衝突會顯示出來，已變更的繫結可以逐一重設。
- 快速鍵（動作和巨集）可以輸入（`ctrl-alt-d`），或用欄位旁的鍵盤按鈕錄製：按下按鍵，一秒內的第二個按鍵會形成按鍵序列。在您的配置上會輸入字元的 Ctrl+Alt 快速鍵（AltGr，例如 `ctrl-alt-q` 在德文鍵盤上是 `@`）會顯示警告，因為在終端機中字元優先。

<img src="docs/animations/keymap.gif" width="100%" alt="設定 > 鍵盤：快速鍵預設集從 Windows 終端機切換到 MobaXterm，再切換到 tmux，下方的繫結隨之改變">

</details>

<details>
<summary><b>外觀、設定檔與設定</b></summary>

- 淺色、深色或跟隨 Windows。輔色：Rift 紫或您自己的顏色。
- 視窗背景：Mica、壓克力、純色，或您選擇的圖片（PNG、JPEG、WebP），附模糊和調暗滑桿。Rift 會在其設定資料夾中保留圖片的複本。
- Windows 11 風格的功能表和快顯功能表，支援鍵盤導覽和快速鍵提示。數字遵循
  介面語言（德文為 `1,5`，英文為 `1.5`）。
- 設定檔：各自獨立的資料夾、身分識別和連線組合，例如工作和家用。可從側邊欄切換；在 設定 > 設定檔 中建立、重新命名、複製和刪除。
- 設定頁面：外觀、終端機、本機殼層、連線、小工具、身分識別、鍵盤、巨集、設定檔、儲存空間、更新、關於。搜尋方塊可找到任何設定，每個頁面都可一鍵重設。
- 新連線的預設值（連接埠、使用者、保持連線）、連線逾時、有開啟的工作階段時的關閉確認。
- 設定資料夾：`%APPDATA%\Rift`、您選擇的任何資料夾（Rift 會移動檔案），或可攜式模式。
- **十種語言**：英文、德文、西班牙文、法文、巴西葡萄牙文、俄文、簡體和繁體中文、日文和韓文，跟隨 Windows 顯示語言或手動設定。除英文和德文外，其餘都是 AI 翻譯，尚未經母語人士檢查。

<img src="docs/animations/background.gif" width="100%" alt="設定：視窗背景從純色切換為圖片，移動模糊和調暗滑桿，然後顯示新背景上的終端機">

</details>

<details>
<summary><b>歡迎頁面</b></summary>

- 第一次啟動時：選擇您之前使用的工具（Windows 終端機 / OpenSSH、MobaXterm、Royal TS、PuTTY、
  XPipe、tmux），Rift 會設定快速鍵、複製與貼上、游標和鈴聲以配合，並提供匯入其連線。
- 可自訂語言、主題、輔色、字型和大小並即時預覽，勾選 `%USERPROFILE%\.ssh` 中現有的金鑰以及執行中的 SSH 代理程式，將它們轉換為身分識別，並選擇設定資料夾。
- 只會詢問一次殼層整合（預先選取自動，並說明它的作用，以及它會將一小段指令碼傳送到工作階段中）。
- 一切都已預先選取：按 Enter 套用，按 Esc 略過。可在 設定 > 關於 中重新開啟。

</details>

## 預設快速鍵

Windows 終端機預設集。預設值絕不會從殼層拿走單純的 Ctrl+字母鍵。所有
繫結都可以在 設定 > 鍵盤 中變更。

| 動作 | 按鍵 |
|---|---|
| 命令選擇區 | Ctrl+Shift+P |
| 快速連線 | Ctrl+Shift+N |
| 新增索引標籤 / 複製索引標籤 | Ctrl+Shift+T / Ctrl+Shift+D |
| 新增本機殼層索引標籤 | Ctrl+Shift+L |
| 關閉窗格 | Ctrl+Shift+W |
| 下一個 / 上一個索引標籤 | Ctrl+Tab / Ctrl+Shift+Tab |
| 前往索引標籤 1 到 8 | Ctrl+Alt+1 到 8 |
| 向右 / 向下分割 | Alt+Shift++ / Alt+Shift+- |
| 在窗格之間移動焦點 | Alt+方向鍵 |
| 調整窗格大小 | Alt+Shift+方向鍵 |
| 最大化 / 還原窗格 | Ctrl+Shift+Z |
| 檔案面板 | Ctrl+Shift+E |
| 複製 / 貼上 | Ctrl+Shift+C / Ctrl+Shift+V |
| 搜尋 | Ctrl+Shift+F |
| 執行巨集 | Ctrl+Shift+M |
| 上一個 / 下一個命令（殼層整合） | Ctrl+上 / Ctrl+下 |
| 命令歷程記錄 | Ctrl+Shift+R |
| 放大 / 縮小 / 重設 | Ctrl++ / Ctrl+- / Ctrl+0 |
| 向上 / 向下捲動一頁 | Ctrl+Shift+PageUp / PageDown |
| 全螢幕 | F11 |
| 設定 | Ctrl+, |

在側邊欄中：Enter 開啟，Shift+Enter 在分割窗格中開啟，F2 編輯，Del 刪除，Alt+上/下 移動。在 RDP 索引標籤中，
Ctrl+Alt+Home 會將鍵盤交還給 Rift。

## 安全性模型

- **機密資料絕不會寫入磁碟或記錄。** 密碼、金鑰密碼片語和匯入的私密金鑰存放在
  Windows 認證管理員中（DPAPI，繫結到您的 Windows 使用者）。設定檔不含任何機密資料，因此外洩的設定檔只會暴露主機名稱。設定檔以不可部分完成的方式寫入。
- **嚴格檢查主機金鑰**，依據 `%USERPROFILE%\.ssh\known_hosts`（與 OpenSSH 共用，包括雜湊項目、`@revoked` 和 `[host]:port`）。未知的主機會顯示指紋，並在信任之前詢問。已變更的金鑰（包括已變更的金鑰類型）或已撤銷的金鑰會在驗證之前封鎖連線，顯示舊的和新的指紋，並且不寫入任何內容。沒有「全部接受」的選項。RDP 伺服器憑證以相同方式檢查；FTPS 憑證可以釘選。
- **可選用的 Windows Hello 鎖定。** 儲存的密碼和金鑰在閒置 N 分鐘、Windows 鎖定或睡眠後，需要再次通過
  Windows Hello（臉部、指紋或 PIN）。預設關閉。它可防範坐在您已解鎖電腦前的其他人，但無法防範以您身分執行的惡意程式。
- **網路路徑上的金鑰檔案預設會被拒絕。** 開啟共用或網路磁碟機上的金鑰，可能會將您的 Windows 認證傳送到該伺服器；可透過設定允許受信任的共用。
- **已解鎖的金鑰預設保持鎖定。** 「記住已解鎖的金鑰」需主動啟用；開啟後，解密後的金鑰只會保留在記憶體中，直到 Rift 結束，且在您關閉時會被捨棄。
- **匯入的內容不會自行執行任何東西。** 分享的設定檔和匯入會顯示啟動命令、連接埠轉送、跳板主機和代理程式轉送，並在您未允許時將其關閉；代理程式轉送絕不會被匯入開啟。
- **損壞的設定檔絕不會被無聲無息地覆寫。** 手動編輯過或被截斷的檔案會被重新命名為
  `*.bad-<timestamp>`，應用程式會以錯誤橫幅啟動。
- **已簽署的更新。** Rift 透過 HTTPS 檢查 GitHub Releases（可以關閉）。每個版本都附帶安裝程式，以及一個小型資訊清單 `rift-release <version> <sha256 of installer>`，以 ed25519
  金鑰簽署（`ssh-keygen -Y sign`，命名空間 `rift-release`）。公開金鑰內建於二進位檔中。Rift 會驗證簽章和雜湊，要求嚴格較新的版本（不允許降級），否則不會執行任何東西。您可以用 `ssh-keygen -Y verify` 自行驗證下載的檔案；公開金鑰是
  `src/update.rs` 中的 `RELEASE_PUBKEY`。在開啟「自動安裝更新」時（預設開啟，僅在檢查開啟時有效），新版本會在背景下載並驗證到 `%LOCALAPPDATA%\Rift\updates`，通知會提供「立即重新啟動」，否則會在您關閉 Rift 時靜默安裝。在安裝程式執行之前，Rift 會鎖定檔案並再次檢查簽章和雜湊，因此磁碟上被換掉的檔案絕不會執行。關閉該開關時，通知會改為提供一鍵安裝。在「立即重新啟動」或「安裝並重新啟動」之後，Rift 會自行重新啟動，絕不使用系統管理員權限。
- **殼層整合只會輸入固定的指令碼。** 在自動模式下，Rift 只會將二進位檔中的一行固定內容（不插入使用者資料或伺服器輸出）傳送到 SSH 終端機工作階段（絕不傳送到 SFTP、
  FTP 或 RDP），且僅在登入殼層自我回報為 bash、zsh 或 fish 之後，在設定了啟動命令時絕不傳送，在殼層已經傳送 OSC 133 標記時也絕不傳送。您在最初那一小段時間輸入的內容會保留在記憶體中（最多 64 KiB，絕不記錄），並在殼層就緒後原樣接續送出，因此不會與指令碼混在一起。如果這樣行不通，您的輸入會在幾秒後送出，而不進行設定；按 Ctrl+C 可略過等待。要求輸入密碼或其他任何內容的登入不會收到指令碼。如果設定失敗後畫面上沒有提示字元，只會傳送您輸入內容的第一行，且不含 Enter，Rift 會明確告知。其他使用者的殼層（`sudo su -`、`sudo -i`、`su - user`）也會收到指令碼，但僅在看起來像殼層提示字元的空白行上傳送，絕不會在詢問密碼時傳送。在此之前您輸入的內容（包括密碼）會直接送往伺服器，既不保留也不記錄。該殼層有自己的 nonce，您離開後即失效；這類命令中只有 root 的命令會進入歷程記錄。不會在伺服器上寫入任何內容。自動是預設值；您可以在歡迎頁面、設定中以及針對每個連線關閉它。透過它看到的命令列會保留在記憶體中供歷程記錄選擇器使用，絕不記錄。指令碼片段帶有每個工作階段隨機的 nonce；
  回報的命令列和歷程記錄項目都需要它，因此伺服器輸出或巢狀殼層無法在歷程記錄中植入命令。（因此 4.4 之前的 bash 沒有歷程記錄。）歷程記錄項目為單行，不含控制字元或不可見的雙向字元，並以括號貼上插入。除非您開啟，否則 Windows 通知不會包含命令。
- 發行簽署金鑰留在維護者的電腦上，絕不會放在儲存庫或 CI 中。

## 隱私權

Rift 不收集任何資料，也沒有帳戶。除了您自己的連線之外，唯一的網路存取是
對 GitHub Releases 的更新檢查，可以在設定中關閉。

## 效能

Windows 11 上的發行版建置，取中位數：

| | |
|---|---|
| 冷啟動到第一個畫面，20 個資料夾中的 500 個連線 | **~260 ms**（Rift 自己的程式碼：~11 ms） |
| 50 ms 延遲下，金鑰登入到殼層就緒 | **~435 ms**（Windows 版 OpenSSH：~540 ms） |
| 50 ms 延遲下的密碼登入 | **~370 ms** |
| IPv6 位址沒有回應的主機 | **~265 ms**，而不是 2 秒逾時 |
| 回顯往返，按鍵到畫面緩衝區 | **~66 µs**，按鍵絕不等待終端機 |
| 輸出輸送量 | **~100 MiB/s**，在 UI 執行緒之外剖析，隨下一個畫面繪製 |
| 5 個開啟的工作階段閒置時 | 一個 CPU 核心的 **~0.5 %**，**~25 MB** 私人記憶體 |
| 安裝程式 | **9 MiB**，單一 exe，不需要安裝執行階段 |

做法：啟動路徑上沒有任何緩慢的東西，索引標籤在與連線相同的一次點擊中開啟，針對 IPv6/IPv4 使用
happy eyeballs (RFC 8305)，終端機和殼層要求一起傳送，RSA 不等待
伺服器的演算法清單，金鑰解密在網路執行緒之外進行，游標只會
在使用中的視窗內閃爍。

所有數字及其重現方式：[docs/benchmarks.md](docs/benchmarks.md)。

## 安裝

從 [Releases](https://github.com/MinecollYT/rift/releases)
頁面下載 `Rift-Setup-<version>.exe` 並執行。它會依使用者安裝到 `%LOCALAPPDATA%\Programs\Rift`，不需要系統管理員權限（資料夾可以變更）。解除安裝時會保留您的設定，除非您勾選「移除設定」。

可攜式模式：將 `rift.portable` 檔案放在 `rift.exe` 旁，設定檔就會保存在 exe 旁。

安裝程式目前還沒有 Authenticode 簽章，因此第一次下載時 SmartScreen 會發出警告。請改為檢查
發行簽章，做法見[安全性模型](#安全性模型)。

需要 Windows 11 (x64)。

## 常見問題

<details>
<summary><b>我可以從 PuTTY、MobaXterm 或 WinSCP 匯入我的工作階段嗎？</b></summary>

可以：PuTTY、MobaXterm、WinSCP、XPipe 和 `~/.ssh/config`（側邊欄的設定檔功能表或命令選擇區，「從 ... 匯入」）。當歡迎頁面找到您之前使用的工具的工作階段時，會為該工具提供匯入。預覽會顯示
哪些會匯入、哪些會略過；密碼不會被
帶入。

</details>

<details>
<summary><b>Rift 會使用我現有的 <code>known_hosts</code> 和金鑰嗎？</b></summary>

會。主機金鑰讀取自並寫入 `%USERPROFILE%\.ssh\known_hosts`，與 OpenSSH 使用的是同一個檔案。
金鑰檔案會就地使用（只儲存路徑），Windows OpenSSH 代理程式和 Pageant
可作為身分識別使用。

</details>

<details>
<summary><b>我的設定檔在哪裡，可以同步嗎？</b></summary>

預設為 `%APPDATA%\Rift`，或您在 設定 > 儲存空間 中選擇的任何資料夾，或在可攜式模式下位於 exe 旁。這些檔案不含機密資料，
因此同步資料夾沒有問題；機密資料會留在每台電腦的認證
管理員中。

</details>

<details>
<summary><b>我可以在工作上使用 Rift 嗎？</b></summary>

請見[授權](#授權)。Rift 僅供個人使用。在工作中或公司內使用，需要
與作者另訂書面協議。

</details>

## 狀態與已知限制

Rift 還很年輕。自動化測試涵蓋：設定檔處理、主機金鑰邏輯、對處理序內伺服器的 SSH 用戶端、
對本機測試伺服器的 SFTP 和 FTP/FTPS、終端機模擬和命令
區塊、匯入、設定檔分享、已簽署更新的驗證。需主動啟用的整合測試會在 Docker 中，針對真實的 OpenSSH、vsftpd、xrdp 和 puttygen 執行 SSH、
SFTP、FTP/FTPS、RDP、金鑰和匯入路徑，
並在真實的 bash、zsh 和 fish 中測試殼層整合。每個檢視都經過三輪
螢幕擷取畫面稽核（英文和德文，淺色和深色）。

限制：

- 僅支援 Windows 11 x64。沒有 Authenticode 簽章（SmartScreen 警告）。
- 2026-12-13 新增的大部分功能（選擇區、快速連線、視窗、本機殼層、檔案面板、SFTP 索引標籤、金鑰管理員、工具、記錄、醒目提示、代理程式轉送、Windows Hello、RDP、停駐、殼層整合），以及側邊欄拖放順序和刪除的復原（2026-12-14），
  其邏輯有自動化測試，但尚未針對真實伺服器手動逐項操作過。
- RDP：尚未針對啟用 NLA 的 Windows 主機手動測試。沒有音訊、磁碟機重新導向、RD
  閘道或 Kerberos；僅支援文字剪貼簿。對 xrdp（無 NLA）輸入錯誤密碼時，最後會停在 xrdp 自己的登入畫面，因此 Rift 無法將其顯示為驗證錯誤（對 Windows 和 NLA 則可以）。
- 殼層整合：當縮窄視窗而截斷被標記的儲存格時，命令的標記會被捨棄。
  bash 不會回報命令列本身，因此 Rift 從畫面上讀取；伺服器上的地區設定錯誤時，換行的命令列可能會被截斷。
- 檔案面板：尚不支援資料夾上傳或下載。
- 對同一台伺服器的分割窗格和索引標籤，各自會開啟自己的 SSH 連線。
- 從 Royal TS 和 mRemoteNG 匯入：尚未支援（它們需要匯出檔）。沒有雲端同步（刻意如此）。
- `cargo audit` 沒有回報漏洞。它只對間接相依的 crate 發出警告：已無人維護的
  `atomic-polyfill`、`instant`、`paste`、`pin-utils`、`rustls-pemfile`、`ttf-parser`、`zbus_names`、
  `zvariant`、`zvariant_derive`（大多來自 GPUI），以及 `heapless` 0.7 的不健全（unsoundness）通知（來自 IronRDP 的智慧卡支援）。

## 從原始碼建置

您需要 Windows 11、穩定版 Rust 工具鏈（rustup 會從 `rust-toolchain.toml` 選取），以及
含 Windows SDK 的 MSVC Build Tools。為您自己的個人使用而建置是可以的。散布建置結果
或修改後的版本則不被允許（請見[授權](#授權)）。

```
cargo build --release
cargo test
```

用於試用的測試伺服器：

- `cargo run --example echo_server` 會在連接埠 2222 啟動本機 SSH 測試伺服器（密碼 `test`）。
- `cargo run --example demo_server` 是螢幕擷取畫面背後的伺服器：它監聽 127.0.0.2
  到 127.0.0.5 的連接埠 22，接受任何使用者搭配密碼 `test` 或任何金鑰，以含殼層整合標記的方式回應一些命令（`fastfetch`、`htop`、`df -h`、`git pull` 等），提供伺服器小工具的資料，並透過 SFTP 提供一個小型的假網站根目錄。
- `scripts/audit-tour.ps1 -Out <folder> -Readme` 會以隔離的可攜式設定中的示範設定檔重新建置 README 螢幕擷取畫面（僅限開發用的 `audit-tour` 功能，絕不會出現在發行版建置中）。搭配
  `-Lang de` 時，會取得用於 `docs/screenshots/de/` 的德文圖片。不搭配
  `-Readme` 時，它會擷取每個檢視以供目視檢查。
- `scripts/docker-tests.ps1` 會在 Docker 中，針對真實的 OpenSSH、vsftpd、xrdp 和
  puttygen 執行整合測試（需主動啟用，需要 Docker，約 1 分鐘；結束後會移除其容器）。

## 致謝

建構於 [GPUI](https://www.gpui.rs/)、[gpui-component](https://github.com/longbridge/gpui-kit)、
[russh](https://github.com/warp-tech/russh)、[alacritty_terminal](https://github.com/alacritty/alacritty)、
[IronRDP](https://github.com/Devolutions/IronRDP) 和許多其他開放原始碼 crate 之上。授權與
來源：[THIRD_PARTY.md](THIRD_PARTY.md)；安裝程式會將每份授權條款文字加入為
`THIRD_PARTY_LICENSES.txt`；設定 > 關於 會開啟授權檔案。Rift 沒有從 GPL 或 AGPL 專案複製任何程式碼。外觀靈感來自
[Arke](https://github.com/Koimsurai/Arke)，並從頭重新打造。

## 授權

[PolyForm Strict 1.0.0](LICENSE)：僅供個人使用。您不得變更或重新散布程式碼或
程式。保留所有其他權利。商業使用只能透過另訂的書面協議；
請透過 [GitHub](https://github.com/MinecollYT) 聯絡作者。

## AI 聲明

Rift 是用 Claude 製作的，但由一個普通人類測試 :)
