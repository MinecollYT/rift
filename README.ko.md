<p align="center"><img src="docs/icons/final/rift.svg" width="96" alt="Rift 로고"></p>

<h1 align="center">Rift</h1>

<p align="center"><b>Windows 11용 네이티브 연결 관리자: SSH, SFTP, FTP/FTPS, RDP, 로컬 셸.</b><br>
GPU로 렌더링하며 Rust로 작성되었습니다. 작은 exe 파일 하나, Electron 없음, 클라우드 없음.</p>

<p align="center">
  <a href="https://github.com/MinecollYT/rift/releases"><img src="https://img.shields.io/github/v/release/MinecollYT/rift?label=release&color=7c3aed" alt="최신 릴리스"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-7c3aed" alt="Windows 11 x64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-PolyForm%20Strict%201.0.0-7c3aed" alt="라이선스: PolyForm Strict 1.0.0"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.ru.md">Русский</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <b>한국어</b></p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/hero-light.png">
  <img src="docs/screenshots/hero.png" alt="Rift 기본 창: 사이드바에 연결 폴더와 그 아래 서버 위젯, 탭 세 개, 활성 탭은 fastfetch를 실행 중인 SSH 터미널과 같은 서버의 SFTP 파일 패널로 분할되어 있음">
</picture>

<div align="center">

### 다운로드

**[최신 릴리스의 Rift-Setup.exe](https://github.com/MinecollYT/rift/releases/latest)** · Windows 11 x64 · 사용자별 설치, 관리자 권한 불필요

</div>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>~260 ms</h3>첫 프레임까지의 콜드 스타트<br><sub>폴더 20개에 연결 500개 기준</sub></td>
    <td align="center" width="25%"><h3>~435 ms</h3>지연 시간 50 ms에서 키 로그인<br><sub>Windows용 OpenSSH: ~540 ms</sub></td>
    <td align="center" width="25%"><h3>0</h3>구성 파일에 저장된 비밀 정보<br><sub>Windows 자격 증명 관리자만 사용</sub></td>
    <td align="center" width="25%"><h3>0</h3>원격 분석, 계정<br>또는 클라우드<br><sub>업데이트 확인만 있으며 끌 수 있음</sub></td>
  </tr>
</table>

## Rift를 사용하는 이유

- **컴퓨터에 접속하는 모든 방법을 하나의 창에서.** SSH 터미널, SFTP 및 FTP 파일 패널, RDP
  데스크톱, 로컬 셸, 간단한 네트워크 도구를 탭과 분할 창으로 나란히 사용합니다.
- **측정 가능한 속도.** 연결 500개 기준 첫 프레임까지 약 260 ms이며, 지연 시간 50 ms에서 키 로그인이
  OpenSSH보다 약 100 ms 빠릅니다. [성능](#성능)을 참조하세요.
- **비밀 정보를 Windows가 보관하는 곳에 보관합니다.** 암호, 암호 문구, 가져온 키는
  Windows 자격 증명 관리자에 저장됩니다. 구성에는 호스트 이름만 있고 자격 증명은 없습니다.
- **호스트 키를 엄격하게 확인합니다.** 알 수 없는 키는 신뢰하기 전에 표시되고, 변경된 키는 연결을
  차단합니다. 이를 끄는 스위치는 없습니다.
- **이미 알고 있는 도구와 잘 맞습니다.** `~/.ssh/config`, PuTTY, MobaXterm, WinSCP, XPipe에서
  가져올 수 있으며, Windows Terminal, MobaXterm, Royal TS, PuTTY, tmux의 단축키 사전 설정으로 시작할 수 있습니다.

## 기능

<table>
  <tr>
    <td width="50%" valign="top"><a href="docs/animations/connect-hostkey.gif"><img src="docs/screenshots/connect.png" alt="web-01 여는 중: 알 수 없는 호스트 키 대화 상자에 127.0.0.2:22의 SHA256 지문이 표시되고 취소와 신뢰하고 연결 단추가 있음"></a><br><b>연결</b><br>한 번의 클릭으로 탭이 열리며, 알 수 없는 호스트 키는 먼저 지문을 보여 줍니다. <a href="docs/animations/connect-hostkey.gif">애니메이션 보기</a>.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/connection-editor.png" alt="web-02의 연결 편집기: 짧은 설명이 있는 SSH 프로토콜, 호스트, 포트, 저장된 로그인 정보, 폴더, 색상 태그와 아이콘, 점프 호스트 bastion, 8080에서 127.0.0.1:80으로의 로컬 포트 포워딩"><br><b>연결 편집기</b><br>점프 호스트와 포트 포워딩을 지원하는 SSH, SFTP, FTP, FTPS, RDP.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-gutter.png" alt="각 명령 왼쪽에 색 막대가 있는 터미널: ls, git pull, uptime, df는 녹색, Permission denied로 실패한 cat /etc/shadow는 빨간색"><br><b>명령 블록</b><br>성공하면 녹색 막대, 실패한 명령은 빨간색 막대이며 마우스를 올리면 종료 코드와 소요 시간이 표시됩니다.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-sticky.png" alt="journalctl의 긴 출력으로 스크롤했을 때 명령줄이 위쪽에 고정되어 있고 오른쪽에 Exit 0이 표시됨"><br><b>고정 명령 머리글</b><br>출력을 스크롤하는 동안 명령이 위쪽에 계속 표시됩니다.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-history.png" alt="터미널 위에 표시된 명령 기록 선택기: journalctl -u nginx -n 80, df -h, uptime, cat /etc/shadow, git pull, ls -la이 나열되어 있고 Enter: 프롬프트에 삽입, Shift+Enter: 실행 안내가 있음"><br><b>명령 기록</b><br>Ctrl+Shift+R로 이전 명령을 나열하며, Enter는 삽입, Shift+Enter는 실행합니다.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/file-permissions-light.png" alt="밝은 테마: /var/www/shop의 shop files 연결 SFTP 탭에 크기, 수정한 날짜, 권한, 소유자, 그룹 열이 있고, deploy.sh의 권한 대화 상자에 8진수 750, 읽기/쓰기/실행 확인란, 소유자 및 그룹 드롭다운이 있음"><br><b>파일 패널</b><br>터미널 옆 또는 별도 탭에서 사용하는 SFTP, FTP, FTPS.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/rdp.png" alt="office-pc의 RDP 탭에서 사용자 이름과 암호를 요청하며 취소와 연결 단추가 있음"><br><b>원격 데스크톱</b><br>Rift 자체 RDP 클라이언트이며 서버 인증서를 호스트 키처럼 확인합니다.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/docking.png" alt="web-01 터미널 분할 창을 파일 패널 위로 끌고 있으며 대상 분할 창의 오른쪽 절반이 놓을 영역으로 강조 표시됨"><br><b>도킹</b><br>탭과 분할 창을 다른 분할 창의 어느 쪽에든 놓거나 별도 창으로 분리합니다.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/key-manager.png" alt="설정 > 로그인 정보: deploy key 로그인 정보와 SSH 키 목록, 키 하나가 펼쳐져 유형, 설명, SHA256 및 MD5 지문, 파일, randomart, 복사, RFC 4716 또는 PuTTY로 저장, 암호 문구 또는 설명 변경, 에이전트에 추가, 서버로 복사 단추가 표시됨"><br><b>키 관리자</b><br>지문과 randomart가 있는 모든 키. 생성, 변환, 서버로 복사.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/macro-confirm.png" alt="web-01과 web-02에 입력될 Restart nginx? 실행 확인 대화 상자에 각 줄 끝에 Enter 기호가 있는 두 줄과 취소, 실행 단추가 표시됨"><br><b>매크로</b><br>세션 하나 또는 여러 개에 보내는 저장된 명령이며 실행 전에 정확한 내용을 보여 줍니다.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/settings-widgets.png" alt="설정 > 위젯: CPU 2 s, RAM 10 s, 디스크 1 min, 부하 10 s, 네트워크 2 s, 가동 시간 1 min, 시스템 5 min이 각각 위치(사이드바 또는 상태 표시줄), 켜기/끄기 스위치, 순서 변경 화살표와 함께 표시됨"><br><b>서버 위젯</b><br>열려 있는 SSH 연결을 통해 읽는 CPU, RAM, 디스크, 네트워크 등.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/import-preview.png" alt="MobaXterm 가져오기 미리 보기: 세션 4개(SSH, RDP, FTP, Work / Lab의 세션 하나)를 가져오며, Rift에 VNC가 없으므로 VNC 세션 하나는 건너뜀. 저장된 암호는 가져오지 않음"><br><b>가져오기</b><br>미리 보기와 함께 ssh config, PuTTY, MobaXterm, WinSCP, XPipe에서 가져옵니다.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/command-palette.png" alt="기본 창 위의 명령 팔레트에 저장된 모든 연결의 호스트가 포함된 연결 항목과 오른쪽 분할 창에서 연결 항목이 나열됨"><br><b>명령 팔레트</b><br>연결, 매크로, 탭 동작, 설정을 퍼지 검색합니다.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/welcome.png" alt="시작 페이지의 사용자 지정 보기: 어떤 앱을 사용하셨나요(Windows Terminal), ~/.ssh/config에서 연결 가져오기, 언어, 테마, 강조 색, 터미널 글꼴, 실시간 미리 보기가 있는 글꼴 크기"><br><b>시작 페이지</b><br>이전에 사용하던 도구를 선택하면 Rift가 해당 도구의 단축키와 복사 및 붙여넣기 방식에 맞춥니다.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-port-check.png" alt="도구 탭에서 127.0.0.2의 22, 80, 443, 3306, 5432, 8080 포트 확인: 22는 열림(ssh), 나머지는 닫힘"><br><b>포트 확인</b><br>목록과 범위, 열림, 닫힘, 필터링됨을 서비스 이름과 함께 표시합니다.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-passphrase.png" alt="암호 문구 모드의 암호 생성기: 대문자로 시작하는 단어 6개와 숫자 하나, 엔트로피 약 68비트"><br><b>암호 및 암호 문구 생성기</b><br>클립보드는 30초 후 다시 비워집니다(변경 가능).</td>
  </tr>
</table>

- **연결**: 색상 태그와 아이콘이 있는 폴더 안의 SSH, SFTP, FTP, FTPS, RDP. 이름순 또는 끌어서 놓기
  순서, 연쇄 점프 호스트, 로컬, 원격, SOCKS5 포트 포워딩.
- **터미널**: 탭과 분할 창, 트루 컬러, 스크롤백 검색, 강조 표시 규칙, 세션 로그, 로컬 셸
  (PowerShell, cmd, WSL).
- **셸 통합**: OSC 133 기반 명령 블록, 프롬프트 간 이동, 오래 걸리는 명령이 끝났을 때의 알림.
- **파일**: 전송 대기열, 안전한 업로드, 권한, 사용자의 편집기에서 편집, 셸 폴더 따라가기를 지원하는
  SFTP, FTP, FTPS 패널.
- **원격 데스크톱**: TLS와 NLA를 지원하는 RDP, 탭에 맞춤, 전체 키보드, 텍스트 클립보드 양방향.
- **도킹과 창**: 모든 분할 창에 모든 콘텐츠, 끌어서 분할하거나 합치기, 분리 창.
- **도구**: 포트 확인, TCP 및 ICMP ping, DNS 조회, 암호 및 암호 문구 생성기.
- **키와 로그인 정보**: 재사용 가능한 로그인, PuTTYgen 스타일의 키 관리자, `.ppk` 변환,
  `ssh-copy-id`, Windows OpenSSH 에이전트 또는 Pageant, 선택 사항인 에이전트 전달.
- **매크로**: 연결별, 폴더별 또는 전역, 자리 표시자와 선택적 확인 단계 포함.
- **서버 위젯**: 사이드바 또는 상태 표시줄의 Linux 서버 상태, 서버에 설치할 것 없음.
- **가져오기와 공유**: ssh config, PuTTY, MobaXterm, WinSCP, XPipe에서 가져오기, 선택적으로 암호화되는
  프로필 내보내기.
- **빠른 연결과 단축키**: 입력란 또는 팔레트에서 `user@host`, 선택 사항인 `ssh://` 링크, 단축키
  사전 설정 5개, 모든 키 재지정 가능.
- **모양과 설정**: 밝게, 어둡게, 강조 색, Mica, Acrylic 또는 이미지 배경, 프로필, 휴대용 모드,
  UI 언어 10개.

[전체 기능 자세히 보기](#전체-기능) · [기본 단축키](#기본-단축키) · [보안 모델](#보안-모델)

## 전체 기능

영역을 클릭하면 펼쳐집니다.

<details>
<summary><b>연결과 프로토콜</b></summary>

- 연결 유형: **SSH**(터미널), **SFTP**(파일 패널만), **FTP**, **FTPS**(명시적 및
  암시적), **RDP**. 로컬 셸은 + 메뉴에서 엽니다(터미널 참조).
- 폴더와 하위 폴더, 색상 태그(9가지 색), 입력하는 대로 필터링하고 일치하는 항목의 폴더 경로를 유지하는
  검색 상자가 있는 사이드바.
- 이름순 또는 직접 정한 순서로 정렬: 연결과 폴더를 폴더의 위, 아래 또는 안으로 끌어 놓습니다
  (Alt+위쪽/아래쪽 화살표, 마우스 오른쪽 단추 메뉴의 "폴더로 이동..."). 알림에서 실행 취소할 수 있습니다. 순서는
  프로필 내보내기에도 포함됩니다.
- 연결이나 폴더를 삭제하면 실행 취소가 있는 알림이 표시됩니다. 항목이 같은 위치에 모든 설정과 함께
  돌아오고, 폴더는 안의 내용도 함께 돌아오며, 저장된 암호와 암호 문구는 알림이 사라질 때까지
  유지됩니다.
- 연결과 폴더의 아이콘: 선택할 수 있는 약 240개(Lucide 기호와 Debian, Proxmox, Docker, PostgreSQL
  같은 OS 및 서비스 로고), 영어와 UI 언어로 검색 가능하며 색상 태그 색으로 칠해집니다. 사이드바와 탭에 표시됩니다.
- 두 번 클릭하거나 Enter를 누르면 새 탭에서 연결이 열리고, Shift+Enter를 누르면 현재 분할 창 옆의 분할
  창에서 열립니다. 폴더의 "모두 열기"는 그 안의 모든 연결을 탭으로 엽니다.
- 마우스 오른쪽 단추 메뉴: 열기, 오른쪽 또는 아래쪽 분할 창에서 열기, 편집(F2), 복제, 삭제(Del), 새
  연결, 새 폴더, 폴더 편집(이름과 아이콘), 아이콘 변경. 폴더를 삭제하면 안의 내용이 한 단계 위로 이동하며
  삭제되는 연결은 없습니다.
- 연결 필드: 이름, 호스트, 포트, 자격 증명, 폴더, 색상 태그, 아이콘, 메모, 시작 명령
  (로그인 후 실행), Keepalive 간격, 점프 호스트, 포트 포워딩, 에이전트 전달, 셸 통합 모드.
  편집기는 프로토콜별로 짧은 설명을 보여 주고 해당 프로토콜이 사용하는 필드만 표시합니다.
- 점프 호스트(ProxyJump), 연쇄도 가능합니다. 각 단계에서 자체 호스트 키를 확인하고 자체
  로그인 정보로 로그인합니다. 삭제되었거나 손상된 점프 호스트는 이유와 함께 경고 아이콘으로 표시됩니다.
- 연결별 포트 포워딩: 로컬(`-L`), 원격(`-R`), 동적 SOCKS5(`-D`).
- 탭은 같은 클릭에서 열리며 셸이 준비될 때까지 "<호스트>에 연결하는 중..."을 표시합니다. 실패하거나 끊어진
  세션은 이유와 함께 "다시 연결", "닫기", "연결 편집"을 표시합니다.
- 사이드바의 선택적 접속 상태 표시(설정 > 연결 > 도구).

</details>

<details>
<summary><b>터미널</b></summary>

- 원하는 레이아웃의 탭과 분할 창(오른쪽으로 분할, 아래쪽으로 분할), 키보드로 포커스 이동과 분할 창 크기 조정,
  탭 복제, 탭 1~8로 이동.
- 256색과 트루 컬러, 전각 및 비 ASCII 텍스트(움라우트, CJK, 이모지), vim과 htop 같은 전체 화면
  프로그램, 스크롤백, 분할 창별 확대/축소, 전체 화면(F11).
- 출력과 스크롤백 검색(Ctrl+Shift+F): 대/소문자 구분, 정규식, 일치 개수, 일치하는 항목 모두
  강조 표시.
- Windows Terminal 방식(선택, Ctrl+Shift+C / V, 선택 항목이 없을 때 Ctrl+C는
  SIGINT, 마우스 오른쪽 단추 메뉴) 또는 PuTTY 방식(선택하면 복사, 마우스 오른쪽 단추로 붙여넣기)의 복사 및 붙여넣기.
- 글꼴, 크기, 줄 높이, 커서 모양(막대, 블록, 밑줄)과 깜박임, 스크롤백
  길이, 벨(끔, 깜박임, 소리).
- 강조 표시 규칙: 원하는 색으로 표시하는 단어 또는 정규식(오류, 경고, 성공
  사전 설정). 표시만 바뀌며 복사와 검색은 원본 텍스트를 사용합니다.
- PuTTY와 같은 세션 로그: 연결별 또는 모든 세션, 탭의 마우스 오른쪽 단추 메뉴에서 시작 및 중지, 일반 텍스트(색상 제거) 또는
  원시. Rift 자체의 로그인 프롬프트는 로그에 기록되지 않지만 에코된 입력은 기록됩니다. 로깅 중인 탭에는
  깜박이는 빨간 점이 표시되며(Windows 애니메이션이 꺼져 있으면 고정, 분할 창에서는 분할 창 머리글에도 표시), 도구 설명에 파일 이름이 나옵니다.
- 로컬 셸 탭: PowerShell 7, Windows PowerShell, cmd, 모든 WSL 배포판, 사용자 지정
  프로필(프로그램, 인수, 시작 폴더, 환경). Ctrl+Shift+L로 기본 셸을 엽니다. 분할,
  검색, 강조 표시, 복사/붙여넣기는 SSH 탭과 같이 작동합니다.

</details>

<details>
<summary><b>셸 통합</b></summary>

셸 통합은 VS Code, Windows Terminal, iTerm2가 사용하는 것과 같은 표시인 OSC 133을 사용하여
출력을 명령 블록으로 바꿉니다.

- 각 명령 왼쪽의 색 막대(녹색은 성공, 빨간색은 오류), 마우스를 올리면 종료 코드와 소요 시간이 표시되며 막대를 클릭하면
  출력이 선택됩니다.
- 긴 출력을 스크롤하는 동안 명령이 위쪽에 고정되며, 클릭하면 그 위치로 이동합니다.
- Ctrl+위쪽 화살표 / Ctrl+아래쪽 화살표로 프롬프트 사이를 이동합니다. 명령이나 그 출력은 마우스 오른쪽 단추 메뉴,
  팔레트 또는 키로 복사합니다.
- 명령 기록 선택기(Ctrl+Shift+R): Enter는 삽입, Shift+Enter는 실행. 메모리에만 보관됩니다.
- 실패한 명령의 수정: `gti status` 뒤에 작은 `git status`가 커서 옆에 나타납니다.
  Tab 또는 클릭으로 삽입하고, Esc를 누르거나 계속 입력하면 숨겨지며, 저절로 실행되지 않습니다. 내장 규칙으로
  PC에서 계산하며([thefuck](https://github.com/nvbn/thefuck)에서 영감을 얻음) 끌 수 있습니다.<br>
  <img src="docs/screenshots/command-fix.png" alt="build-01의 터미널: gti pull이 command not found로 실패하여 빨간 막대가 있고, 새 프롬프트의 커서 옆에 git pull을 제안하는 작은 상자와 Tab 키 안내가 표시됨" width="720">
- 오래 걸리는 명령(기본 10초)이 탭이 보이지 않는 상태에서 끝나면 알림이 표시되며, 클릭하면
  해당 분할 창으로 포커스가 이동합니다.
- 전역 및 연결별 설정: 자동(기본값, Rift가 로그인 후 bash, zsh, fish용 한 줄짜리 작은 스크립트를
  세션에 보내며 서버에는 아무것도 기록되지 않고 폴더 따라가기도 켜짐), 끔, 또는 수동(`.bashrc`, `.zshrc`, `config.fish`에
  복사할 줄). 이미 표시를 보내는 셸(starship, VS Code 설정)은 아무것도 필요하지 않습니다. 로컬 PowerShell 탭에서도
  별도의 스위치로 사용할 수 있으며 cmd는 지원되지 않습니다.
  자동은 그 안에서 `sudo su -`, `sudo -i`, `su - user`로 여는 다른 사용자의 셸에도 적용됩니다.
  4.4 이전의 bash는 명령이 시작되는 시점을 알리지 않으므로, 이러한 셸에서는 명령 기록, 수정 제안, 사용자 전환 후 설정을 사용할 수 없습니다.

</details>

<details>
<summary><b>파일: SFTP, FTP, FTPS</b></summary>

- SSH 탭용 파일 패널(Ctrl+Shift+E): 같은 로그인으로 터미널 옆에서 사용하는 SFTP.
- 파일 전용 탭으로서의 SFTP 연결: 전체 SSH 로그인(키, 에이전트, 점프 호스트, 호스트 키 확인),
  터미널 없음. `sftp://`로 빠른 연결.
- 파일 전용 탭으로서의 FTPS(명시적 및 암시적)와 일반 FTP. 일반 FTP는 먼저 경고합니다(항상, 시작당 한 번 또는
  표시 안 함, "이 연결에 대해 다시 묻지 않음" 포함). FTPS 인증서는 고정할 수 있습니다
  (관대함 또는 엄격함 모드).
- 탐색, 정렬, 이름 바꾸기, 삭제, 새 폴더, 끌어서 놓기 업로드, 다운로드, 진행률과 취소가 있는 전송 대기열.
  업로드는 먼저 `.rift-part` 파일로 저장되므로 업로드에 실패해도 기존 파일이 손상되지 않습니다.
- 권한 대화 상자(8진수 또는 확인란, setuid/setgid/sticky, 폴더는 재귀 적용도 가능)와
  소유자 및 그룹(SFTP), 소유자, 그룹, 권한 열. FTP는 `SITE CHMOD`를 사용합니다. 재귀 변경은
  그 사이에 바뀐 링크를 따라가지 않습니다.
- 자주 쓰는 동작이 있는 도구 모음. 분할 창이 좁으면 더 보기 메뉴로 이동합니다.
- 원격 파일을 사용자의 편집기에서 열기: 저장하면 Rift가 다시 업로드하며 서버의 사본이
  변경된 경우 먼저 묻습니다. 일반 텍스트 형식만 기본 앱으로 열리고 나머지는 메모장으로 열립니다.
- 폴더 따라가기: 패널이 셸의 현재 폴더를 따라갑니다(OSC 7, 도구 모음에서 전환. Rift가
  셸에 추가할 줄을 보여 주거나 셸 통합이 자동일 때 직접 설정합니다).

</details>

<details>
<summary><b>원격 데스크톱(RDP)</b></summary>

- RDP 연결은 Rift 자체 클라이언트(IronRDP)로 탭에서 열립니다: TLS와 NLA/CredSSP, 로그인 정보 또는 직접 입력한 자격 증명의 사용자, 암호,
  도메인, 탭에 맞춤(원격 데스크톱이 탭 크기를 따름) 또는 고정 크기.
- 서버 인증서는 SSH 호스트 키처럼 확인됩니다. 알 수 없는 인증서는 지문과 함께 묻고, 변경된
  인증서는 차단합니다.
- 포커스가 있는 동안 키보드(Win 키와 AltGr 포함)와 마우스가 원격 데스크톱으로 전달됩니다.
  Ctrl+Alt+Home을 누르면 키보드가 다시 Rift로 돌아오며, Ctrl+Alt+Del은 단추로 제공됩니다. 텍스트 클립보드 양방향.

</details>

<details>
<summary><b>도킹과 창</b></summary>

- 모든 분할 창에 모든 콘텐츠: SSH 및 로컬 터미널, RDP 데스크톱, SFTP/FTP 파일 패널, 도구,
  설정을 각각 자체 분할 창과 자체 제목으로 표시합니다. 어느 것이든 분할 창에서 열 수 있습니다(사이드바 메뉴,
  팔레트, + 드롭다운).
- 탭 또는 머리글을 잡은 분할 창을 다른 분할 창으로 끌어 한쪽 가장자리에 놓으면(그 자리에서 분할) 가운데에 놓으면
  (옆에 배치) 됩니다. 분할 창을 탭 표시줄에 놓으면 별도 탭이 되고, 다른 탭에 놓으면 합쳐집니다. 구분선을 끌어
  크기를 조정하고(두 번 클릭: 50/50), 탭 안에서 분할 창을 최대화하고(Ctrl+Shift+Z), 팔레트에서 분할 창을
  서로 바꿉니다. 세션은 이동하는 동안 계속 실행됩니다.
- 분리 창: 탭이나 분할 창을 창 밖으로 끌어 별도 창으로 만들거나 다른 Rift
  창으로 옮깁니다(마우스 오른쪽 단추 메뉴와 팔레트에서도 가능). 터미널과 RDP는 창 사이를 이동할 수 있으며
  파일 패널, 도구, 설정은 해당 창에 남습니다.

</details>

<details>
<summary><b>도구</b></summary>

- 도구 탭: 포트 확인(목록과 범위, 본인 호스트만 검사하라는 안내 포함), TCP 및 ICMP
  ping, DNS 조회, 암호 생성기, 암호 문구 생성기(EFF 단어 목록).
- 복사한 암호는 설정한 시간이 지나면 클립보드에서 삭제됩니다(기본 30초, 0 = 삭제 안 함).

</details>

<details>
<summary><b>키와 로그인 정보</b></summary>

- 로그인 정보는 재사용 가능한 로그인으로, 사용자 이름과 암호, 개인 키 또는 SSH 에이전트로 구성됩니다. 연결은
  로그인 정보를 선택하거나 자체 사용자 이름과 로그인 방법을 사용합니다. 비어 있는 사용자 이름은 연결할 때 묻습니다.
- 암호: Windows 자격 증명 관리자에 저장하거나 연결할 때마다 묻습니다.
- 키: 파일 가져오기, 키 붙여넣기(OpenSSH 또는 PEM), 키 생성, 또는 디스크의 키 파일 가리키기
  (경로만 저장). 선택 사항인 암호 문구 저장. 한 번의 클릭으로 공개 키를 복사합니다.
- PuTTYgen과 같은 키 관리자(설정 > 로그인 정보): `~/.ssh`, 로그인 정보, 에이전트에 있는 모든 키를
  유형, 비트 수, SHA256/MD5 지문, randomart와 함께 표시합니다. Ed25519, ECDSA, RSA
  키 생성, 암호 문구 또는 설명 변경, 에이전트에 추가, 로그인 정보 만들기.
- 변환: PuTTY `.ppk`(v2, v3)와 OpenSSH 상호 변환, PEM/PKCS#8에서 OpenSSH로, 공개 키를 OpenSSH 또는
  RFC 4716으로. PuTTY 가져오기는 요청 시 `.ppk` 키를 변환합니다.
- 열려 있는 탭을 통해 공개 키를 서버로 복사(`ssh-copy-id`와 같음)하며 중복은 추가하지 않습니다.
- SSH 에이전트: Windows OpenSSH 에이전트 또는 Pageant, 필요하면 공개 키 하나로 제한할 수 있습니다.
- 에이전트 전달(`ssh -A`): 연결별, 기본적으로 꺼져 있으며 대상 서버에만 적용됩니다(점프
  호스트에는 적용되지 않음). 연결되어 있는 동안 해당 서버의 root가 사용자의 키를 사용할 수 있으며 편집기가 이를 경고합니다. 프로필
  및 ssh config 가져오기는 이를 켜지 않습니다.
- 선택 사항인 "잠금 해제한 키 기억": 한 번 잠금 해제한 키는 Rift를 닫을 때까지 메모리에서 복호화된 상태로 유지되므로
  이후 연결에서 암호 문구 프롬프트를 건너뜁니다. 기본적으로 꺼져 있으며 디스크에는 기록되지 않습니다.

</details>

<details>
<summary><b>매크로</b></summary>

- 연결별, 폴더별 또는 전역으로 저장된 명령을 탭 표시줄, 마우스 오른쪽 단추 메뉴, 팔레트, Ctrl+Shift+M 또는
  자체 단축키로 세션에 입력합니다.
- 자리 표시자(`{host}`, `{user}`, `{input:...}`), 필요하면 여러 세션에 동시에 전송할 수 있습니다.
- 매크로별 "실행 전에 확인": 입력될 정확한 텍스트를 Enter, 끝의 공백, 숨겨진 문자를 보이게 하여 대상 세션과 함께
  보여 주고 실행을 기다립니다. 제어 문자가 포함된 매크로는 항상 확인합니다.

</details>

<details>
<summary><b>서버 위젯</b></summary>

- 활성 탭 서버의 CPU(기록 포함), RAM과 스왑, 부하, 디스크, 네트워크, 가동 시간, OS,
  그리고 사용자 지정 명령 위젯을 사이드바 또는 상태 표시줄에 표시합니다.
- 열려 있는 SSH 연결을 통해 읽으며 서버에 설치할 것이 없습니다. Linux 서버에서만 사용할 수 있습니다.
- 기본 제공 위젯마다 자체 새로 고침 간격(1초~5분)이 있으며 시간이 된 값은 틱마다 명령 하나를 공유합니다. 활성 탭의
  서버만 조회하며 Rift가 최소화되어 있지 않을 때만 조회합니다.

</details>

<details>
<summary><b>가져오기와 공유</b></summary>

- `~/.ssh/config`(Include, Host 패턴, ProxyJump 포함, 미리 보기에서 선택하면 LocalForward /
  RemoteForward / DynamicForward를 포트 포워딩으로)와 PuTTY
  세션에서 가져오며, 가져올 항목과 건너뛸 항목 및 그 이유를 미리 보여 줍니다.
- 설치된 MobaXterm, WinSCP, XPipe에서 바로 가져오기(내보내기 파일 불필요): SSH, SFTP, RDP, FTP,
  FTPS 세션을 폴더, 키 파일, 점프 호스트(게이트웨이, 터널)와 함께 가져옵니다. 암호는
  읽지 않으며 Rift가 첫 연결 때 묻습니다. 메뉴 항목은 해당 앱의 데이터를 찾은 경우에만
  표시됩니다.
- 프로필을 파일로 내보내 공유할 수 있으며, 필요하면 암호(Argon2id +
  XChaCha20-Poly1305)로 암호화하고 저장된 비밀 정보도 포함할 수 있습니다. 가져올 때 저절로 실행될 항목
  (시작 명령, 포트 포워딩, 점프 호스트, 에이전트 전달)을 보여 주며 허용하지 않으면 끕니다.

</details>

<details>
<summary><b>빠른 연결, 링크, 명령 팔레트, 단축키</b></summary>

- 명령 팔레트(모든 사전 설정에서 Ctrl+Shift+P): 연결, 매크로, 탭 및 분할 창
  동작, 설정 페이지, 가져오기/내보내기, 테마, 언어를 퍼지 검색합니다. `user@host`를 입력하면 연결을 제안합니다.
- 빠른 연결: 사이드바 검색 위의 입력란(Ctrl+Shift+N)에 `user@host:port`를 입력하고
  Enter를 누릅니다. 저장된 연결과 같은 호스트 키 확인과 프롬프트가 적용되며, 탭에서 "연결로 저장"을 사용할 수 있습니다.
  최근 대상 10개가 보관됩니다(비밀 정보 없음).
- `ssh://` 링크: 선택 사항이며 기본적으로 꺼져 있습니다(설정 > 연결). 링크는 저절로 연결하지 않으며
  먼저 묻고 일치하는 저장된 연결을 제안합니다. 실행 중인 Rift가 링크를 받습니다.
- 단축키 사전 설정: Windows Terminal(기본), MobaXterm, Royal TS, PuTTY, tmux(Ctrl+B 접두 키,
  `ctrl-b c` 같은 시퀀스). 각 사전 설정이 정하는 값과 그 출처는
  [docs/presets.md](docs/presets.md)에 있습니다.
- 모든 단축키는 변경하거나 해제할 수 있으며 직접 변경한 내용은 사전 설정 위에 유지됩니다. 충돌은
  표시되고, 변경한 단축키는 하나씩 초기화할 수 있습니다.
- 단축키(동작과 매크로)는 입력(`ctrl-alt-d`)하거나 입력란 옆의
  키보드 단추로 기록합니다. 키를 누르고 1초 안에 두 번째 키를 누르면 시퀀스가 됩니다.
  사용 중인 배열에서 문자를 입력하는 Ctrl+Alt 단축키(AltGr, 예: 독일어
  키보드에서 `ctrl-alt-q`는 `@`)는 터미널에서 문자가 우선하므로 경고가 표시됩니다.

<img src="docs/animations/keymap.gif" width="100%" alt="설정 > 키보드: 단축키 사전 설정을 Windows Terminal에서 MobaXterm으로, 다시 tmux로 전환하자 아래의 바인딩이 바뀜">

</details>

<details>
<summary><b>모양, 프로필, 설정</b></summary>

- 밝게, 어둡게 또는 Windows 설정 따르기. 강조 색: Rift 보라 또는 직접 지정.
- 창 배경: Mica, Acrylic, 단색 또는 원하는 이미지(PNG, JPEG, WebP)와 흐림 및
  어둡기 슬라이더. Rift는 이미지 사본을 구성 폴더에 보관합니다.
- 키보드 탐색과 단축키 안내가 있는 Windows 11 스타일 메뉴와 팝업. 숫자는
  UI 언어를 따릅니다(독일어는 `1,5`, 영어는 `1.5`).
- 프로필: 폴더, 로그인 정보, 연결을 분리한 세트(예: 업무용과 집용). 사이드바에서 전환하고, 설정 > 프로필에서
  만들기, 이름 바꾸기, 복제, 삭제를 합니다.
- 설정 페이지: 모양, 터미널, 로컬 셸, 연결, 위젯, 로그인 정보, 키보드,
  매크로, 프로필, 저장소, 업데이트, 정보. 검색 상자로 모든 설정을 찾을 수 있으며 각 페이지는
  한 번의 클릭으로 초기화할 수 있습니다.
- 새 연결의 기본값(포트, 사용자, Keepalive), 연결 제한 시간, 열린
  세션이 있을 때 닫기 확인.
- 구성 폴더: `%APPDATA%\Rift`, 선택한 아무 폴더(Rift가 파일을 이동), 또는 휴대용 모드.
- **10개 언어**: 영어, 독일어, 스페인어, 프랑스어, 포르투갈어(브라질), 러시아어, 중국어(간체 및
  번체), 일본어, 한국어. Windows 표시 언어를 따르거나 직접 설정합니다. 영어와 독일어를 제외한 언어는 AI로
  번역한 것이며 아직 원어민이 검토하지 않았습니다.

<img src="docs/animations/background.gif" width="100%" alt="설정: 창 배경을 단색에서 이미지로 전환하고 흐림 및 어둡기 슬라이더를 움직인 다음 새 배경 위의 터미널을 보여 줌">

</details>

<details>
<summary><b>시작 페이지</b></summary>

- 처음 시작할 때 이전에 사용하던 도구(Windows Terminal / OpenSSH, MobaXterm, Royal TS, PuTTY,
  XPipe, tmux)를 선택하면 Rift가 단축키, 복사 및 붙여넣기, 커서, 벨을 그에 맞게 설정하고 해당 도구의
  연결을 가져오도록 제안합니다.
- 언어, 테마, 강조 색, 글꼴과 크기를 실시간 미리 보기와 함께 사용자 지정하고, `%USERPROFILE%\.ssh`의 기존 키와
  실행 중인 SSH 에이전트의 키를 선택하여 로그인 정보로 만들고, 구성
  폴더를 선택합니다.
- 셸 통합에 대해 한 번 묻습니다(자동이 미리 선택되어 있으며 동작 방식과 세션에 작은
  스크립트를 보낸다는 점을 설명).
- 모든 항목이 미리 선택되어 있습니다. Enter를 누르면 적용되고 Esc를 누르면 건너뜁니다. 설정 > 정보에서 다시 열 수 있습니다.

</details>

## 기본 단축키

Windows Terminal 사전 설정입니다. 기본값은 셸에서 Ctrl+문자 키를 빼앗지 않습니다. 모든
바인딩은 설정 > 키보드에서 변경할 수 있습니다.

| 동작 | 키 |
|---|---|
| 명령 팔레트 | Ctrl+Shift+P |
| 빠른 연결 | Ctrl+Shift+N |
| 새 탭 / 탭 복제 | Ctrl+Shift+T / Ctrl+Shift+D |
| 새 로컬 셸 탭 | Ctrl+Shift+L |
| 분할 창 닫기 | Ctrl+Shift+W |
| 다음 / 이전 탭 | Ctrl+Tab / Ctrl+Shift+Tab |
| 탭 1~8로 이동 | Ctrl+Alt+1~8 |
| 오른쪽 / 아래쪽으로 분할 | Alt+Shift++ / Alt+Shift+- |
| 분할 창 간 포커스 이동 | Alt+화살표 키 |
| 분할 창 크기 조정 | Alt+Shift+화살표 키 |
| 분할 창 최대화 / 복원 | Ctrl+Shift+Z |
| 파일 패널 | Ctrl+Shift+E |
| 복사 / 붙여넣기 | Ctrl+Shift+C / Ctrl+Shift+V |
| 검색 | Ctrl+Shift+F |
| 매크로 실행 | Ctrl+Shift+M |
| 이전 / 다음 명령(셸 통합) | Ctrl+위쪽 화살표 / Ctrl+아래쪽 화살표 |
| 명령 기록 | Ctrl+Shift+R |
| 확대 / 축소 / 초기화 | Ctrl++ / Ctrl+- / Ctrl+0 |
| 한 페이지 위로 / 아래로 스크롤 | Ctrl+Shift+PageUp / PageDown |
| 전체 화면 | F11 |
| 설정 | Ctrl+, |

사이드바에서는 Enter로 열기, Shift+Enter로 분할 창에서 열기, F2로 편집, Del로 삭제, Alt+위쪽/아래쪽 화살표로 이동합니다. RDP 탭에서는
Ctrl+Alt+Home이 키보드를 Rift로 돌려줍니다.

## 보안 모델

- **비밀 정보는 디스크나 로그에 절대 기록되지 않습니다.** 암호, 키 암호 문구, 가져온 개인 키는
  Windows 자격 증명 관리자(DPAPI, Windows 사용자에 바인딩)에 저장됩니다. 구성 파일에는 비밀 정보가 없으므로
  구성이 유출되어도 호스트 이름만 노출됩니다. 구성 파일은 원자적으로 기록됩니다.
- **호스트 키를 엄격하게 확인합니다.** `%USERPROFILE%\.ssh\known_hosts`(OpenSSH와 공유하며
  해시된 항목, `@revoked`, `[host]:port` 포함)와 대조합니다. 알 수 없는 호스트는 지문을 표시하고 신뢰하기 전에
  묻습니다. 변경된 키(키 유형 변경 포함) 또는 해지된 키는 인증 전에 연결을
  차단하고, 이전 지문과 새 지문을 표시하며, 아무것도 기록하지 않습니다.
  "모두 수락" 옵션은 없습니다. RDP 서버 인증서도 같은 방식으로 확인하며 FTPS 인증서는
  고정할 수 있습니다.
- **선택 사항인 Windows Hello 잠금.** 저장된 암호와 키는 N분의 유휴 시간, Windows 잠금 또는 절전 후에
  다시 Windows Hello(얼굴, 지문 또는 PIN)가 필요합니다. 기본적으로 꺼져 있습니다. 잠금이 해제된 PC 앞의
  다른 사람은 막지만, 사용자 권한으로 실행되는 악성 코드는 막지 못합니다.
- **네트워크 경로의 키 파일은 기본적으로 거부됩니다.** 공유 폴더나 네트워크 드라이브의 키를 열면
  Windows 자격 증명이 해당 서버로 전송될 수 있으므로, 신뢰하는 공유는 설정으로 허용할 수 있습니다.
- **잠금 해제한 키는 기본적으로 잠긴 상태로 유지됩니다.** "잠금 해제한 키 기억"은 선택 사항이며 켜면 복호화된
  키가 Rift가 종료될 때까지 메모리에만 보관되고, 끄면 삭제됩니다.
- **가져오기로 저절로 실행되는 것은 없습니다.** 공유한 프로필과 가져오기는 시작 명령,
  포트 포워딩, 점프 호스트, 에이전트 전달을 보여 주고 허용하지 않으면 끕니다. 에이전트
  전달은 가져오기로 켜지지 않습니다.
- **손상된 구성은 조용히 덮어쓰지 않습니다.** 직접 편집했거나 잘린 파일은
  `*.bad-<timestamp>`로 이름이 바뀌고 앱은 오류 배너와 함께 시작됩니다.
- **서명된 업데이트.** Rift는 HTTPS로 GitHub Releases를 확인합니다(끌 수 있음). 각 릴리스에는
  설치 프로그램과 ed25519 키(`ssh-keygen -Y sign`, 네임스페이스 `rift-release`)로 서명된 작은 매니페스트
  `rift-release <version> <sha256 of installer>`가 포함됩니다. 공개 키는
  바이너리에 내장되어 있습니다. Rift는 서명과 해시를 검증하고, 엄격하게 더 높은 버전만 허용하며(다운그레이드 불가) 그 외에는
  아무것도 실행하지 않습니다. `ssh-keygen -Y verify`로 다운로드를 직접 검증할 수 있으며 공개 키는
  `src/update.rs`의 `RELEASE_PUBKEY`입니다.
  "업데이트 자동 설치"(기본적으로 켜져 있으며 업데이트 확인이 켜져 있을 때만)가 켜져 있으면 새 릴리스를
  백그라운드에서 `%LOCALAPPDATA%\Rift\updates`로 다운로드하고 검증하며, 알림에서
  "지금 다시 시작"을 제공하고, 그렇지 않으면 Rift를 닫을 때 자동으로 설치됩니다. 설치 프로그램이
  실행되기 직전에 Rift는 파일을 잠그고 서명과 해시를 다시 확인하므로 디스크에서 바뀐 파일은 실행되지 않습니다.
  스위치가 꺼져 있으면 알림에서 한 번의 클릭으로 설치할 수 있습니다. Rift는 "지금 다시 시작" 또는 "설치 및 다시 시작"을 누르면
  스스로 다시 시작되며 관리자 권한은 사용하지 않습니다.
- **셸 통합은 고정된 스크립트만 입력합니다.** 자동 모드에서 Rift는 바이너리에 있는 고정된 한 줄(사용자 데이터나
  서버 출력은 끼워 넣지 않음)을 SSH 터미널 세션에만(SFTP, FTP, RDP에는 절대 안 함), 로그인 셸이 bash, zsh, fish라고
  스스로 알린 후에만, 시작 명령이 설정되어 있거나 셸이 이미 OSC 133 표시를 보내고 있으면 절대 보내지 않습니다.
  그 몇 초 동안 입력한 내용은 메모리에 보관되며(최대 64 KiB, 로그에는 기록 안 함) 셸이 준비되면
  그대로 이어서 전송되므로 스크립트와 섞이지 않습니다. 설정이 되지 않으면 몇 초 후 설정 없이 입력이
  전송되며, Ctrl+C를 누르면 대기를 건너뜁니다. 암호나 다른 것을 묻는 로그인에는
  스크립트를 보내지 않습니다. 설정에 실패한 후 화면에 프롬프트가 없으면 입력의 첫 줄만
  Enter 없이 전송되며 Rift가 이를 알려 줍니다.
  다른 사용자의 셸(`sudo su -`, `sudo -i`, `su - user`)에도 스크립트를 보내지만, 셸 프롬프트로 보이는 빈 줄에서만 보내고 암호를 묻는 곳에는 절대
  보내지 않습니다. 그때까지 입력한 내용은 암호를 포함해 서버로 바로 전달되며 보관되거나 로그에 기록되지 않습니다. 그 셸은 자체 논스를 받고, 셸에서 나가면 그 논스는 무효가
  됩니다. 이러한 명령 중에서는 root의 명령만 기록에 들어갑니다.
  서버에는 아무것도 기록되지 않습니다. 자동이 기본값이며 시작 페이지, 설정, 연결별로 끌 수 있습니다. 이를 통해 확인된 명령줄은
  명령 기록 선택기를 위해 메모리에 보관되며 로그에는 기록되지 않습니다. 스니펫에는 세션마다 무작위 논스가 포함되며
  보고된 명령줄과 기록 항목에는 이 논스가 필요하므로 서버 출력이나 중첩된 셸이 기록에
  명령을 심을 수 없습니다.
  (이 때문에 4.4 이전의 bash에는 기록이 없습니다.)
  기록 항목은 한 줄이며 제어 문자나 보이지 않는
  양방향 문자가 없고 괄호 붙여넣기(bracketed paste)로 삽입됩니다. Windows 알림에는 직접 켜지 않는 한 명령이
  포함되지 않습니다.
- 릴리스 서명 키는 관리자의 PC에만 있으며 저장소나 CI에는 절대 두지 않습니다.

## 개인정보 보호

Rift는 아무것도 수집하지 않으며 계정이 없습니다. 사용자의 연결 외에 유일한 네트워크 접근은
GitHub Releases에 대한 업데이트 확인이며 설정에서 끌 수 있습니다.

## 성능

Windows 11의 릴리스 빌드, 중앙값:

| | |
|---|---|
| 폴더 20개에 연결 500개 기준 첫 프레임까지의 콜드 스타트 | **~260 ms**(Rift 자체 코드: ~11 ms) |
| 지연 시간 50 ms에서 셸이 준비될 때까지의 키 로그인 | **~435 ms**(Windows용 OpenSSH: ~540 ms) |
| 지연 시간 50 ms에서 암호 로그인 | **~370 ms** |
| IPv6 주소가 응답하지 않는 호스트 | 2초 제한 시간 대신 **~265 ms** |
| 에코 왕복, 키에서 화면 버퍼까지 | **~66 µs**, 키는 터미널을 기다리지 않음 |
| 출력 처리량 | **~100 MiB/s**, UI 스레드 밖에서 구문 분석하고 다음 프레임에 그림 |
| 세션 5개를 연 상태의 유휴 | CPU 코어 하나의 **~0.5 %**, 전용 메모리 **~25 MB** |
| 설치 프로그램 | **9 MiB**, exe 하나, 설치할 런타임 없음 |

방법: 시작 경로에 느린 작업이 없음, 연결과 같은 클릭에서 탭이 열림, IPv6/IPv4용
Happy Eyeballs(RFC 8305), 터미널과 셸 요청을 함께 전송, 서버의 알고리즘 목록을 기다리지 않는 RSA,
네트워크 스레드 밖에서 키 복호화, 활성 창에서만 깜박이는 커서.

모든 수치와 재현 방법: [docs/benchmarks.md](docs/benchmarks.md).

## 설치

[Releases](https://github.com/MinecollYT/rift/releases) 페이지에서 `Rift-Setup-<version>.exe`를
다운로드하여 실행하세요. 관리자 권한 없이 `%LOCALAPPDATA%\Programs\Rift`에 사용자별로 설치됩니다(폴더는
변경할 수 있음). 제거할 때 "설정 제거"를 선택하지 않으면 설정이 유지됩니다.

휴대용 모드: `rift.exe` 옆에 `rift.portable` 파일을 두면 구성이 exe 옆에 보관됩니다.

설치 프로그램에는 아직 Authenticode 서명이 없으므로 처음 다운로드할 때 SmartScreen이 경고합니다. 대신
[보안 모델](#보안-모델)에 설명된 대로 릴리스 서명을 확인하세요.

Windows 11(x64)이 필요합니다.

## FAQ

<details>
<summary><b>PuTTY, MobaXterm, WinSCP의 세션을 가져올 수 있나요?</b></summary>

네. PuTTY, MobaXterm, WinSCP, XPipe, `~/.ssh/config`에서 가져올 수 있습니다(사이드바의 프로필 메뉴 또는 명령
팔레트의 "...에서 가져오기"). 시작 페이지는 이전에 사용하던 도구의 세션을 찾으면 가져오기를 제안합니다. 미리 보기에서 가져올 항목과
건너뛸 항목이 표시되며 암호는 가져오지 않습니다.

</details>

<details>
<summary><b>Rift가 기존 <code>known_hosts</code>와 키를 사용하나요?</b></summary>

네. 호스트 키는 OpenSSH가 사용하는 것과 같은 파일인 `%USERPROFILE%\.ssh\known_hosts`에서 읽고 그곳에
기록합니다. 키 파일은 그 자리에서 사용하며(경로만 저장), Windows OpenSSH 에이전트와 Pageant도
로그인 정보로 사용할 수 있습니다.

</details>

<details>
<summary><b>구성은 어디에 있으며 동기화할 수 있나요?</b></summary>

기본적으로 `%APPDATA%\Rift`이고, 설정 > 저장소에서 선택한 아무 폴더 또는 휴대용 모드에서는 exe 옆입니다. 파일에는
비밀 정보가 없으므로 동기화되는 폴더를 사용해도 괜찮습니다. 비밀 정보는 각 PC의 자격 증명 관리자에
남습니다.

</details>

<details>
<summary><b>직장에서 Rift를 사용할 수 있나요?</b></summary>

[라이선스](#라이선스)를 참조하세요. Rift는 개인 전용입니다. 직장이나 회사에서 사용하려면
작성자와 별도의 서면 계약이 필요합니다.

</details>

## 상태 및 알려진 제한 사항

Rift는 아직 초기 단계입니다. 자동화된 테스트가 다루는 범위: 구성 처리, 호스트 키 로직, 프로세스 내 서버를 상대로 한 SSH 클라이언트,
로컬 테스트 서버를 상대로 한 SFTP 및 FTP/FTPS, 터미널 에뮬레이션과 명령
블록, 가져오기, 프로필 공유, 서명된 업데이트 검증. 선택적 통합 테스트는 Docker의 실제 OpenSSH, vsftpd, xrdp, puttygen을 상대로
SSH, SFTP, FTP/FTPS, RDP, 키, 가져오기 경로를 실행하고, 실제 bash, zsh, fish에서
셸 통합을 실행합니다. 모든 화면은 세 차례의 스크린샷 감사 라운드(영어와 독일어, 밝게와 어둡게)에서
확인되었습니다.

제한 사항:

- Windows 11 x64 전용입니다. Authenticode 서명 없음(SmartScreen 경고).
- 2026-12-13에 추가된 대부분의 기능(팔레트, 빠른 연결, 창, 로컬 셸, 파일 패널, SFTP
  탭, 키 관리자, 도구, 로깅, 강조 표시, 에이전트 전달, Windows Hello, RDP, 도킹,
  셸 통합)과 사이드바 끌어서 놓기 순서 및 삭제 실행 취소(2026-12-14)는
  로직에 대한 자동화된 테스트가 있지만 실제 서버를 상대로 직접 클릭해 확인하지는 않았습니다.
- RDP: NLA가 있는 Windows 호스트를 상대로 직접 테스트하지 않았습니다. 오디오, 드라이브 리디렉션, RD
  게이트웨이, Kerberos는 지원하지 않으며 텍스트 클립보드만 지원합니다. xrdp(NLA 없음)에서는 잘못된 암호가 xrdp 자체
  로그인 화면에서 끝나므로 Rift가 인증 오류로 표시할 수 없습니다(Windows와 NLA에서는 표시됨).
- 셸 통합: 창 너비를 줄여 표시된 셀이 잘리면 명령의 표시가 사라집니다.
  bash는 명령줄 자체를 보고하지 않으므로 Rift가 화면에서 읽으며, 서버의 로캘이 잘못된 경우
  줄 바꿈된 줄이 잘릴 수 있습니다.
- 파일 패널: 폴더 업로드 및 다운로드는 아직 지원하지 않습니다.
- 같은 서버로의 분할 창과 탭은 각각 자체 SSH 연결을 엽니다.
- Royal TS와 mRemoteNG에서 가져오기: 아직 지원하지 않습니다(내보내기 파일이 필요함). 클라우드 동기화 없음(의도된 사항).
- `cargo audit`는 취약점을 보고하지 않습니다. 전이 크레이트에 대해서만 경고합니다: 유지 관리되지 않는
  `atomic-polyfill`, `instant`, `paste`, `pin-utils`, `rustls-pemfile`, `ttf-parser`, `zbus_names`,
  `zvariant`, `zvariant_derive`(대부분 GPUI를 통해), 그리고 `heapless` 0.7의 안전하지 않은 코드(unsoundness) 알림
  (IronRDP의 스마트 카드 지원을 통해).

## 소스에서 빌드

Windows 11, 안정 Rust 툴체인(rustup이 `rust-toolchain.toml`에서 선택), Windows SDK가 포함된
MSVC Build Tools가 필요합니다. 개인적인 용도로 빌드하는 것은 허용됩니다. 빌드나 수정된 버전의
배포는 허용되지 않습니다([라이선스](#라이선스) 참조).

```
cargo build --release
cargo test
```

시험해 볼 수 있는 테스트 서버:

- `cargo run --example echo_server`는 포트 2222에서 로컬 SSH 테스트 서버를 시작합니다(암호 `test`).
- `cargo run --example demo_server`는 스크린샷에 사용된 서버입니다. 127.0.0.2에서 127.0.0.5까지의 포트 22를
  수신 대기하고, 암호 `test` 또는 아무 키로 모든 사용자를 받아들이며, 몇 가지 명령(`fastfetch`, `htop`, `df -h`, `git pull` 등)에
  셸 통합 표시와 함께 응답하고, 서버
  위젯에 데이터를 공급하며, SFTP로 작은 가짜 웹 루트를 제공합니다.
- `scripts/audit-tour.ps1 -Out <folder> -Readme`는 격리된 휴대용 구성의 데모 프로필로 README 스크린샷을
  다시 만듭니다(개발 전용 `audit-tour` 기능, 릴리스 빌드에는 포함되지 않음).
  `-Lang de`를 지정하면 `docs/screenshots/de/`용 독일어 이미지를 만듭니다.
  `-Readme` 없이 실행하면 육안 확인을 위해 모든 화면을 캡처합니다.
- `scripts/docker-tests.ps1`은 Docker의 실제 OpenSSH, vsftpd, xrdp,
  puttygen을 상대로 통합 테스트를 실행합니다(선택 사항, Docker 필요, 약 1분, 끝나면 컨테이너를 제거).

## 크레딧

[GPUI](https://www.gpui.rs/), [gpui-component](https://github.com/longbridge/gpui-kit),
[russh](https://github.com/warp-tech/russh), [alacritty_terminal](https://github.com/alacritty/alacritty),
[IronRDP](https://github.com/Devolutions/IronRDP)와 그 밖의 많은 오픈 소스 크레이트를 기반으로 만들었습니다. 라이선스와
출처: [THIRD_PARTY.md](THIRD_PARTY.md). 설치 프로그램은 모든 라이선스 전문을
`THIRD_PARTY_LICENSES.txt`로 추가하며, 설정 > 정보에서 라이선스 파일을 엽니다. Rift는 GPL 또는 AGPL 프로젝트의 코드를 복사하지 않습니다. 디자인은
[Arke](https://github.com/Koimsurai/Arke)에서 영감을 얻어 처음부터 다시 만들었습니다.

## 라이선스

[PolyForm Strict 1.0.0](LICENSE): 개인 용도 전용입니다. 코드나 프로그램을 변경하거나 재배포할 수 없습니다.
그 밖의 모든 권리는 보유됩니다. 상업적 사용은 별도의 서면 계약으로만 가능하며,
[GitHub](https://github.com/MinecollYT)를 통해 작성자에게 문의하세요.

## AI 면책 조항

Rift는 Claude로 만들었지만 평범한 사람이 테스트했습니다 :)
