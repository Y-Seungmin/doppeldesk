<div align="center">

[English](https://github.com/Y-Seungmin/doppeldesk/blob/main/README.md) · 한국어

<img src="crates/doppel/assets/readme-icon.png" width="96" height="96" alt="">

# doppeldesk

**AI 에이전트를 위한 두 번째 Windows 데스크탑.**

<img src="https://img.shields.io/badge/license-MIT-20c9a7" alt="license: MIT"> <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-20c9a7" alt="Windows 10 and 11"> <img src="https://img.shields.io/badge/MCP-Claude%20Code%20%C2%B7%20Codex-20c9a7" alt="MCP">

<img src=".github/readme/hero.webp" width="100%" alt="에이전트가 숨은 데스크탑에서 가입 양식을 채우다 암호 칸에서 멈추고 사람에게 묻는 모습">

</div>

<table>
<tr>
<td width="33%" valign="top">
<img src=".github/readme/card2-own.jpg" width="100%" alt="">
<h3>자기만의 데스크탑</h3>
에이전트는 숨은 데스크탑에서 실제 Windows 앱을 열고 조작합니다. 사용자의 데스크탑에서는 아무것도 움직이지 않습니다: 커서를 뺏지 않습니다. 브라우저와 Electron 앱은 따로 자기 프로필로 돕니다.
</td>
<td width="33%" valign="top">
<img src=".github/readme/card2-control.jpg" width="100%" alt="">
<h3>언제든 직접 조작</h3>
실시간으로 지켜보다가 <kbd>Ctrl</kbd>+<kbd>]</kbd>를 누르면 직접 조작합니다. 돌려줄 때까지 에이전트는 기다리고 화면도 보지 못합니다.
</td>
<td width="33%" valign="top">
<img src=".github/readme/card2-asks.jpg" width="100%" alt="">
<h3>암호 앞에서는 묻기</h3>
암호 칸에서 에이전트는 (doppeldesk 스킬이 시키는 대로) 멈추고 그 단계를 사용자에게 넘깁니다. 암호 칸의 값은 에이전트에게 절대 알리지 않습니다.
</td>
</tr>
</table>

<p align="center">
<sub><b>TESTED WITH</b></sub><br>
<a href="https://docs.anthropic.com/en/docs/claude-code"><kbd><img src="https://www.google.com/s2/favicons?domain=claude.ai&sz=64" width="16" valign="middle" alt=""> Claude Code</kbd></a>&nbsp;
<a href="https://github.com/openai/codex"><kbd><img src="https://www.google.com/s2/favicons?domain=openai.com&sz=64" width="16" valign="middle" alt=""> Codex</kbd></a>
</p>

<p align="center">
<sub><b>CONNECTS WITH</b></sub><br>
<a href="https://antigravity.google"><kbd><img src="https://www.google.com/s2/favicons?domain=antigravity.google&sz=64" width="16" valign="middle" alt=""> Antigravity</kbd></a>&nbsp;
<a href="https://cursor.com"><kbd><img src="https://www.google.com/s2/favicons?domain=cursor.com&sz=64" width="16" valign="middle" alt=""> Cursor</kbd></a>&nbsp;
<a href="https://opencode.ai"><kbd><img src="https://www.google.com/s2/favicons?domain=opencode.ai&sz=64" width="16" valign="middle" alt=""> OpenCode</kbd></a>&nbsp;
<a href="https://hermes-agent.nousresearch.com"><kbd><img src="https://www.google.com/s2/favicons?domain=nousresearch.com&sz=64" width="16" valign="middle" alt=""> Hermes Agent</kbd></a>&nbsp;
<kbd>+ any MCP client</kbd>
<br><sub><a href="#설치">에이전트에 doppeldesk를 등록하는 법 →</a></sub>
</p>

<div align="center">

<picture>
  <source media="(prefers-color-scheme: light)" srcset=".github/readme/banner-mid-light.png">
  <img src=".github/readme/banner-mid-dark.png" width="100%" alt="에이전트는 자기 데스크탑을 갖고, 사용자는 자기 데스크탑을 지킵니다.">
</picture>

</div>

## 설치

```powershell
irm https://raw.githubusercontent.com/Y-Seungmin/doppeldesk/main/install.ps1 | iex
```

exe 하나, 관리자 권한 없음, 텔레메트리 없음. Claude Code, Codex와 그 밖의 MCP 클라이언트에서 씁니다. 그다음 에이전트에게 이렇게 말하세요:

> doppeldesk로 Edge 열어서 내일 날씨 찾아 줘

<details>
<summary><b>설치가 하는 일</b> — 스위치(<code>-Claude</code>, <code>-Codex</code>, <code>-Skill</code>, <code>-Uninstall</code>...), 설치 없이 doppel.exe 쓰기, 쓰는 폴더</summary>

위 줄은 PowerShell에서, 사용자 권한으로(관리자 권한 없이) 실행합니다. 이 줄은 최신 릴리스의 `doppel.exe`와 그 `.sha256`을 GitHub에서 받고, 둘이 맞지 않으면 멈추고, 그것을
`%LOCALAPPDATA%\Programs\doppeldesk`에 복사한 뒤 그 폴더를 PATH에 넣습니다. Claude Code나 Codex에 등록하고 에이전트 스킬도 설치하려면 스위치를 붙여
실행하세요:

```
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/Y-Seungmin/doppeldesk/main/install.ps1))) -Claude -Codex -Skill
```

`-Version <version>`은 릴리스를 고르고(0.2.1까지는 zip이라 그 릴리스 페이지에서 받아 풀기), `-Exe <file>`은 이미 받은
`doppel.exe`를 설치하고(그 `.sha256`이 옆에 있어야 함),
`-Uninstall`은 폴더와 PATH 항목을 지웁니다(에이전트 등록은 `claude mcp remove -s user doppeldesk`, 프로젝트 하나에 등록했으면
그 프로젝트 폴더에서 `-s local`로도, 또는 `codex mcp remove doppeldesk`로 지움). `-Skill`은 스킬을 Claude Code가 읽는 곳(`~/.claude/skills`)에 둡니다. 다른
에이전트에는 `doppel skill install --dir <그 스킬 폴더>`를 실행하세요. 돌고 있는 doppel 위에 설치해도 됩니다: 돌고
있는 파일은 옆으로 이름이 바뀌고, 그 파일로 돌던 프로그램이 끝난 뒤의 첫 설치가 지웁니다. 에이전트는 다시 시작하면 새 것을 씁니다. 그 폴더에서 돌고 있는
doppeldesk 트레이와 보기 창은 먼저 닫힙니다(각자의 끝내기·닫기 버튼과 같은 길, 설치 뒤 트레이는 다시 뜸). 5초 안에 안
닫히는 것이 있으면 폴더를 건드리기 전에 멈춥니다. `-Uninstall`은 그 폴더에서 에이전트의 MCP 서버가 돌고 있으면 아무것도
닫거나 지우지 않고 멈추니, doppeldesk를 쓰는 에이전트를 먼저 닫으세요. 도우미가 옆에 따로
있던 0.2.1 위에 설치하면(`doppel-guest.exe`는 옆으로 옮겨졌다 지워지고 다른 파일도 지워짐) 아직 0.2.1을 돌리는
에이전트는 다시 시작할 때까지 새 세션을 못 엽니다.

설치 없이 릴리스의 `doppel.exe`를 둔 곳에서 바로 써도 됩니다: 더블클릭하면 트레이와 보기 창이 뜹니다. 그 폴더의
PowerShell에서(PATH에 없으니 `.\`를 붙여) `.\doppel.exe register`가 그 자리 그대로 Claude Code에 등록하는 명령을
출력합니다. 그 명령을 실행하세요. Codex는 `codex mcp add doppeldesk -- "<doppel.exe 전체 경로>" mcp`. doppel.exe는 경로에
`&`, `%`, `^`가 없는 폴더에 두세요: npm으로 깐 에이전트 명령(claude든 codex든)은 .cmd라 받은 경로를 다시 읽습니다.
PowerShell에서는 큰따옴표 안 경로의 `$`나 백틱(`` ` ``)을 변수나 이스케이프로 읽으니, 그런 경로는 작은따옴표로 감싸세요(`register`가 출력하는 대로).
에이전트는 exe를 경로로 기억하니 옮긴 뒤에는 다시 등록하세요. `.\doppel.exe licenses`는 안에 든 것들의 라이선스를 출력합니다(릴리스에는 THIRD-PARTY-NOTICES.txt도 따로 있음).

폴더는 새것이거나, 비어 있거나, 다른 것 없이 doppeldesk만 설치된 경우에만 씁니다: 다른 파일이 있거나 링크(정션,
심볼릭 링크)가 있는 폴더는 건드리지 않습니다. 설치는 폴더에 빈 파일 `.doppeldesk`를 남기는데, 이 폴더가 doppeldesk의
것이라는 표지입니다(릴리스에는 없음). `-Uninstall`은 이것을 마지막에 지우므로, doppel이 아직 돌고 있어서 중간에
멈춘 제거도 다시 실행하면 마저 끝납니다. 예전 릴리스 zip을 손으로 푼 폴더에는 표지가 없습니다: 스크립트를 그 폴더에
돌리기 전에 빈 `.doppeldesk`를 넣거나(`New-Item <folder>\.doppeldesk`) 폴더를 비우세요. 받은 `doppel.exe`(와 그
`.sha256`)를 두는 폴더는 설치할 곳이 아닙니다: 다른 폴더(기본 폴더)에 설치하거나, 위처럼 그 `doppel.exe`를 그 자리에서
쓰세요. 이 규칙들은 잘못 준 `-Dir` 같은
실수를 막습니다. 스크립트가 도는 동안 사용자 권한으로 도는 다른 프로그램이 폴더를 바꾸는 것까지는 막지 않습니다.

다른 MCP 클라이언트는 아래 **도구**, **빌드**, **다른 클라이언트**의 [다른 클라이언트](#다른-클라이언트)를 보세요.

</details>

<details>
<summary><b>백엔드</b> — 숨은 데스크탑(모든 에디션) 또는 Windows Sandbox(Pro)</summary>

| Windows 에디션 | 백엔드 | 무엇인지 |
|---|---|---|
| Pro / Enterprise / Education | Windows Sandbox | 쓰고 버리는 VM. 그 안에서 도우미(`doppel.exe`에 들어 있는 게스트)가 돌고, 연결된 폴더로 호스트와 주고받습니다. |
| Home (또는 `backend: "hidden"`) | 숨은 데스크탑 | 사용자 세션 안의 두 번째 데스크탑 객체(`CreateDesktop`)로, 약 0.1초면 준비됩니다. 스크린샷은 `PrintWindow`로 합성하고, 입력은 창 메시지로 들어가며 실제 마우스나 키보드는 쓰지 않습니다. 클릭은 웹/Electron, 표준 Win32 컨트롤, Godot 4에서 동작합니다. 마우스 버튼 상태를 실제 마우스에서 읽는 앱은 그 상태를 쓰는 동작을 놓칩니다: Tk는 클릭과 끌기를, Godot 4는 끌기의 일부를(슬라이더는 왼쪽 끌기를 따라가지만, 끌어서 하는 텍스트 선택은 안 늘어나고 가운데·오른쪽 끌기는 안 됨) 놓치고, 게임은 포인터를 못 따라갈 수 있습니다. 키와 휠은 Tk와 Godot에 들어가지만, 키보드를 직접 읽는 프로그램(Blender)은 키도 무시합니다. 층(layered) 오버레이 창의 비치는 부분도 거기서는 클릭을 받습니다. 주 모니터만 됩니다. 보안 경계가 아닙니다: 프로그램은 사용자 권한으로 돕니다. 사용자 데스크탑에 이미 열려 있는 프로그램(같은 프로필의 브라우저)은 창을 거기에 열 수 있습니다. 그 위에서 시작한 것은 모두 job object에 들어가서 세션과 함께 끝납니다. |

상태: **초기**. 숨은 데스크탑에서 v1 도구 18개를 처음부터 끝까지 돌려 봅니다(`scripts/mcp_tools.py hidden`, `scripts/mcp_batch.py`, `scripts/handoff.py`). 클립보드 도구 둘은 거기서 거절되는 데까지만 봅니다(사용자의 클립보드를 같이 쓰게 되므로, 아래 참고). Windows Sandbox에서는 처음 열 개를 돌려 봤고(`scripts/mcp_sandbox.py`, `scripts/mcp_tools.py`), 나머지는 거기서 다 돌려 보지는 않았습니다. Windows 11 Pro에서 시험했습니다. Windows 10 Education 22H2(19045)에서는 Windows Sandbox를 끈 숨은 데스크탑(Windows Home이 쓰는 백엔드)에서 Edge, 스크린샷, UI 트리, `doppel watch`, 트레이 메뉴와 끝내기, Ctrl+], Microsoft 한국어 IME의 한글 조합과 한자 변환, 돌려주기, 화면 배율 100%와 125%, SmartScreen 경고를 확인했습니다. Windows 11 Home 25H2(26200, ARM64 프로세서)에서는 x64 doppel.exe가 Windows의 x64 에뮬레이션으로 돌고, Home에는 Windows Sandbox가 없어 숨은 데스크탑에서 세션 시작과 끝내기(남는 것 없음), Edge, 창 기다리기, 스크린샷, 창 목록, UI 트리, Ctrl+]로 넘겨받기, Microsoft 한국어 IME의 한글 입력, 돌려주기, 화면 배율 125%를 확인했습니다. S 모드에서는 돌지 않습니다.

### 숨은 데스크탑에서 앱 실행하기

숨은 데스크탑은 사용자 세션을 같이 쓰므로, 사용자 데스크탑에서 이미 돌고 있는 프로그램이 새 창을 가져갑니다: 사용자의
Edge가 열려 있을 때 Edge를 시작하면 창이 에이전트 화면이 아니라 사용자 화면에 나타납니다. 그래서 `launch`는 브라우저와
Electron 앱에 세션 전용 프로필 폴더를 붙여 별도 인스턴스로 띄웁니다. 폴더는 새로 만든 빈 폴더이고(로그아웃 상태: 사용자의
로그인이 하나도 없음) 세션이 끝나면 지워집니다. `launch`가 에이전트의 인자 앞에 붙이는 것:

| 앱 | 에이전트가 직접 주지 않으면 붙는 것 |
|---|---|
| Edge | `--user-data-dir=<folder> --inprivate` (`--inprivate`가 없으면 새 Edge 프로필이 사용자의 Windows Microsoft 계정으로 스스로 로그인하고 사용자 데이터를 동기화해 들여옴) |
| Chrome, Brave, Vivaldi, Opera, Chromium | `--user-data-dir=<folder>` |
| VS Code(Insiders 포함) | `--user-data-dir=<folder> --extensions-dir=<folder>` |
| Firefox | `-profile <folder>` |
| Cursor, Windsurf, Slack, Discord, Obsidian, Notion, Figma | `--user-data-dir=<folder>` |

폴더는 `%LOCALAPPDATA%\doppeldesk\hidden\<서버 프로세스 번호>\profiles` 아래에 생깁니다. 세션 뒤에도 프로필을 남기려면
에이전트가 직접 폴더를 줄 수 있습니다(`--user-data-dir=<folder>`, Firefox는 `-profile <folder>`. 한 번, 정확히 이 철자로).
같은 스위치를 다른 철자로 주면 프로그램마다 받아들이는 철자가 달라서 거절됩니다.

탐색기와 Office는 이렇게 떼어 낼 수 없습니다. 조직 정책(UserDataDir)으로 프로필 폴더가 정해진 Edge와 portable VS Code
(`Code.exe` 옆에 `data` 폴더가 있는 것)도 마찬가지로, 무엇을 줘도 그 폴더를 씁니다. 이것들에는 Sandbox 백엔드를 쓰세요.

Windows Sandbox를 쓸 수 있는 곳에서도 숨은 데스크탑을 기본으로 하려면(에이전트가 설치된 프로그램과 파일을 쓰게),
MCP 서버 환경에 `DOPPEL_BACKEND=hidden`을 넣으세요(Claude Code:
`claude mcp add -s user doppeldesk -e DOPPEL_BACKEND=hidden -- "C:\path\to\doppel.exe" mcp`, 쓰는 doppel.exe의 전체 경로로;
`install.ps1 -Claude`처럼 이미 등록돼 있으면 먼저 `claude mcp remove -s user doppeldesk`; `-s user` 없이 `claude mcp add`로
한 프로젝트에만 등록한 것은 그 프로젝트에서 먼저 쓰이니 그 폴더에서 `-s local`로도 지우세요). `sandbox`와 `auto`(기본값)도 됩니다.
`session_start`에 `backend`를 직접 주면 그것이 이깁니다. 숨은 데스크탑은 보안 경계가 아닙니다: 에이전트가 거기서 하는 일은
사용자의 실제 파일에 일어납니다.

숨은 데스크탑은 클립보드도 같이 씁니다(같은 window station에 있음): 에이전트가 복사하면 사용자가 복사해 둔 것이 바뀌고,
붙여 넣으면 사용자의 클립보드가 에이전트의 앱으로 들어갑니다. 같은 이유로 `clipboard_get`, `clipboard_set`과 복사·잘라내기·
붙여넣기 키(`ctrl+c/x/v`, `ctrl+insert`, `shift+insert`, `shift+delete`를 `key`로 보낼 때)는 MCP 서버 환경에
`DOPPEL_SHARED_CLIPBOARD=1`을 넣지 않는 한 숨은 데스크탑에서 거절됩니다(Claude Code:
`claude mcp add -s user doppeldesk -e DOPPEL_SHARED_CLIPBOARD=1 -- "C:\path\to\doppel.exe" mcp`, 이미 등록돼 있으면 먼저 `claude mcp remove -s user
doppeldesk`, 위처럼 `-s local`도; 둘 다 넣으려면 `-e`를 둘 줌). Windows Sandbox에는 자기 클립보드가 있어서
(doppeldesk가 클립보드 공유를 끔) 거기서는 늘 됩니다. 앱 자체의 복사·붙여넣기(메뉴나 버튼)는 이렇게 막을 수 없습니다. 그게
중요하면 Sandbox를 쓰세요. `doppel view`에서 사용자가 직접 보내는 입력은 거르지 않습니다: 사용자의 클립보드이니까요. 새
프로필은 처음 시작할 때 온라인에 접속할 수 있습니다(VS Code는 채팅 확장을 설치함). 이 중 어느 것도 별도의 기계인 Windows
Sandbox에는 해당하지 않습니다. `scripts/mcp_apps.py`가 Edge와 VS Code를 이렇게 실행하고 사용자 데스크탑에 아무것도
닿지 않는지 확인합니다.

</details>

<details>
<summary><b>하는 일과 하지 않는 일</b> — 텔레메트리 없음, 코드 주입 없음, 보안 경계 아님</summary>

- **텔레메트리 없음.** doppeldesk에는 네트워크 코드도 HTTP 라이브러리도 없고, 아무것도 보고하지 않습니다(텔레메트리도,
  업데이트 확인도 없음). MCP 클라이언트와는 stdin/stdout으로, 에이전트 데스크탑의 도우미와는
  `%LOCALAPPDATA%\doppeldesk` 아래 파일로 주고받습니다. 사용자가 넘긴 파일은 있는 자리에서 읽습니다(네트워크 공유에서
  고른 바탕 그림은 그 공유에서 읽음). 에이전트가 시작한 프로그램은 평소처럼 네트워크를 씁니다(브라우저처럼).
  Windows Sandbox 세션은 `network: false`로 시작하거나 Windows 정책이 Windows Sandbox의 네트워크를 끄지 않는 한
  네트워크가 있습니다.
- **다른 프로그램에 코드를 넣지 않음.** DLL 주입도, 다른 프로세스에 거는 훅도 없습니다. 숨은 데스크탑에서는 에이전트의
  클릭과 키가 창 메시지로 그 창들에 들어가고 스크린샷은 `PrintWindow`에서 나옵니다. Windows Sandbox에서는 전부 샌드박스
  안에서 일어납니다. 사용자의 마우스와 키보드를 움직이거나 누르는 일은 없습니다.
- **관리자 권한 없음.** 사용자 권한으로 돕니다. 스스로 쓰는 곳은 `%LOCALAPPDATA%\doppeldesk`(세션 파일),
  `HKCU\Software\doppeldesk`(`doppel watch` 설정), 그리고 `doppel skill install`을 실행했을 때 에이전트 스킬 폴더의
  스킬 파일뿐입니다. Windows Sandbox는 Windows 기능으로 한 번 켜야 하고 그때 관리자가 필요합니다. 숨은 데스크탑은
  아무것도 필요 없습니다.
- **보안 경계가 아님.** 숨은 데스크탑에서 에이전트의 프로그램은 사용자의 파일과 네트워크를 가진 사용자 권한으로 돕니다.
  Windows Sandbox는 별도의 기계이고 쓰고 나면 버려집니다. 숨은 데스크탑에서 `launch`는 받은 명령을 돌리는
  프로그램(cmd, PowerShell, pwsh, PowerShell ISE, conhost, Windows Terminal, WSL, bash, sh, wscript, cscript, mshta, 그리고 .bat과
  .cmd 파일)을 거절합니다. 이것들은 에이전트의 셸 명령 승인 없이 사용자 권한으로 명령을 돌리기 때문입니다. MCP 서버
  환경에 `DOPPEL_ALLOW_SHELL=1`을 넣으면(백엔드의 `DOPPEL_SHARED_CLIPBOARD`와 같은 방법) 띄우고, 그때 `launch`를
  허용하는 것은 셸을 허용하는 것과 같습니다. 프로그램 이름으로만 판단합니다: 에이전트가 실수로 사용자의 셸 명령 승인을
  건너뛰는 것을 막는 장치이고, 일부러 돌아가는 것은 막지 못합니다. 다른 이름의 셸(이름을 바꾼 복사본, 링크, 8.3 짧은 이름,
  뒤에 `::$DATA`를 붙인 이름)과 받은 것을 실행하는 다른 프로그램(Python, Node, 파일을 여는 Explorer)은 그대로 뜹니다:
  `launch`를 허용하면 에이전트가 어떤 프로그램이든 사용자 권한으로 띄울 수 있습니다. doppeldesk 스킬은 에이전트에게 이
  거절을 돌아가지 말라고 합니다. 처음에는 도구를 하나씩 승인하거나, 셸이 늘 뜨는 Windows Sandbox를 쓰세요. 암호 칸 앞에서 멈추고 사용자에게 넘기는 것은 doppeldesk 스킬이 에이전트에게 시키는
  일이고, 도구가 강제하지는 않습니다. 암호 칸의 값은 그 프로그램이 암호 칸이라고 알릴 때만(UI Automation의
  IsPassword, 또는 Win32 입력칸의 ES_PASSWORD 스타일) 숨겨집니다(v1 도구 참고).
- **서명 안 됨.** `doppel.exe`를 처음 실행할 때 Windows SmartScreen이 경고할 수 있습니다("Windows의 PC 보호": 추가
  정보, 실행). 받은 파일을 확인하려면 그 해시를 릴리스의 `.sha256` 파일 첫 칸과 비교하세요(소문자로 되어 있고,
  PowerShell의 `-eq`는 대소문자를 가리지 않음). exe 경로가 `$z`에 있으면
  `(Get-FileHash -LiteralPath $z).Hash -eq (Get-Content -LiteralPath "$z.sha256").Split(' ')[0]`이 맞는 파일에서
  `True`를 냅니다(`install.ps1`은 이것을 스스로 확인합니다). 0.3.0부터의 릴리스(이 저장소가 공개된 동안 만든 것)에는
  GitHub 빌드 출처 증명(attestation)도 붙어서, doppel.exe가 이 저장소의 워크플로로 만들어졌음을 알려 줍니다:
  `gh attestation verify <doppel.exe> -R Y-Seungmin/doppeldesk`.
- **숨은 데스크탑에서 안 되는 것:** 실제 마우스를 읽는 프로그램은 에이전트의 클릭이나 끌기를 무시합니다(Tk는 둘 다
  무시하지만 키와 휠은 들어가니 포커스는 Tab으로 옮기면 됩니다. Godot 4는 클릭은 되고 끌기는 일부만 됩니다).
  키보드를 직접 읽는 프로그램은 키도 무시합니다(Blender). OpenGL로, 또는 일부 앱에서 Vulkan으로 그리는 창은
  스크린샷에 검거나 회색으로 나옵니다(GPU로 그린 창은 앱이 DXGI로 내보낼 때만 `PrintWindow`가 받음. 시험한 Intel GPU
  한 대에서는 Blender의 Vulkan은 보이고 Godot의 Vulkan과 Minecraft Java는 안 보임). 그런 앱은 보이는 옵션으로 띄우면
  됩니다(Blender `--gpu-backend vulkan`, Godot `--rendering-driver d3d12`. Minecraft Java는 거기서 보이는 옵션이
  없었음). 한 창에서 다른 창으로 끌어다 놓기(OLE drag and drop)도 안 됩니다.
  PowerShell 콘솔 창에 친 한국어는 들어가지 않습니다(cmd에서는 들어감). Windows 11 Pro에서 해 봤고, Windows 10
  Education 22H2와 Windows 11 Home 25H2(ARM64)에서는 백엔드의 상태 문단에 적은 것만 확인했습니다. S 모드에서는 돌지
  않습니다.

</details>

<details>
<summary><b>에이전트 지켜보기</b> — 보기 창, 트레이, 조작 잡기</summary>

```
doppel watch
```

를 실행하면 원격 데스크탑처럼 에이전트의 데스크탑을 보여 주는 창이 열립니다: 풀컬러 화면(초당 최대 약 10장), 에이전트가
클릭하는 곳으로 미끄러져 가는 포인터와 클릭마다 생기는 고리, 그리고 방금 한 일을 말하는 아래쪽 줄(예: "저장" 클릭,
글자 입력). 포인터와 에이전트 이름표는 MCP 클라이언트가 알려 주는 이름에서 고른 에이전트 색을 따릅니다(Claude Code,
Codex, Gemini, Antigravity, OpenCode, Hermes, Cursor는 제 색이 있고(Antigravity는 Gemini 색), 다른 에이전트는 이름에
따른 색이며, 같이 돌고 있는 에이전트끼리는 남은 색이 있는 한 겹치지 않음: 제 색 말고 다섯 가지). 곧 클릭할 곳에는 모서리 괄호가 좁혀 들어옵니다. 머리줄에는 에이전트와 그
데스크탑이 나오고, 아래쪽 줄은 상태를 한 단어로 시작합니다(작업 중, 대기 중, 조작 중, 끊김). 화면 오른쪽에는 창이 그
세션을 보여 주기 시작한 뒤 에이전트가 한 일의 기록이 최신순으로 각각 얼마 전인지와 함께 나옵니다(폭이 760보다 좁은 창에는
자리가 없음). 화면은 카메라처럼 에이전트를 따라갑니다: 에이전트가 일하는 창으로 다가가고(최대 2.4배, 글자를 치는 곳에는 더
가까이), 동작이 화면 가운데를 벗어날 때만 움직이며, 동작 없이 4초가 지나면 데스크탑 전체를 다시 보여 줍니다. 오른쪽 아래
작은 지도가 지금 화면이 데스크탑의 어디인지 보여 줍니다. 머리줄의 스위치로 따라가기와 데스크탑 전체 중에서 고릅니다.
지켜보는 동안 화면 위에서 휠을 굴리면 포인터를 중심으로 확대되고, 더블클릭하면 둘 사이를 오갑니다.
**Ctrl+]**(또는 그 스위치 왼쪽의 버튼)로 조작을 잡습니다(그동안 카메라는 그 자리에 섭니다): 창 안에서 한 클릭, 끌기, 휠,
키가 에이전트 데스크탑으로 갑니다(화면 테두리가 에이전트 색이 됨). Ctrl+]를 다시 누를 때까지입니다. 제목 표시줄이나 테두리를
잡고 끄는 창은 포인터를 따라오고, 창 안에서 끄는 것은 버튼을 놓을 때 만들어집니다. 로그인이나 "로봇이 아닙니다" 확인처럼
에이전트가 사용자에게 남긴 일에 쓰세요.

에이전트와 사용자는 차례를 주고받습니다. 사용자가 조작하는 동안 에이전트는 멈춥니다: 모든 도구가 거절되고 데스크탑을 볼
수도 없으니, 사용자가 친 암호는 사용자의 것으로 남습니다. Ctrl+]를 다시 누르면 데스크탑을 돌려주고, 에이전트는 사용자가
얼마나 잡고 있었는지와 어느 창이 바뀌었는지 듣습니다. 에이전트가 먼저 사용자를 부를 수도 있습니다(`hand_off` 도구): 그러면
화면 위 띠에 필요한 것이 나오고, 트레이에 알림이 뜨며, 에이전트는 사용자가 돌려줄 때까지 기다립니다. 조작을 잡은 뒤 Ctrl+]로
돌려주거나, 할 일이 없었다면 "다 했음" 버튼으로 돌려줍니다. 조작하는 중에 창을 닫으면 5초 뒤 에이전트가 차례를 돌려받습니다
(에이전트의 요청은 열린 채 남음). 조작은 한 번에 보기 창 하나만 가집니다: 두 번째 창이나 터미널이 잡으려 하면 그렇다고
듣고 지켜보기로 남습니다. 조작하는 동안 친 것은 남지 않습니다: 보기 창이 읽는 파일에도, 상태 줄에도 없습니다. IME로
조합하는 글자(한글·일본어·중국어)는 에이전트 입력칸의 캐럿 자리에 캐럿 높이로, 밑줄을 그어 화면 위에 보이고, IME가 확정해야
에이전트 데스크탑에 입력됩니다. 캐럿 자리를 알려 주지 않는 프로그램(WPF)에서는 마지막으로 누른 곳 옆에, 아직 누른 적이
없으면 상태 줄에 보입니다. IME 자체의 후보 목록(한자 변환)은 화면 위에 그린 조합 글자 밑에 열립니다. 사용자가
조작하는 동안이나 에이전트가 사용자를 기다리는 동안 에이전트는 세션을 멈출 수 없습니다(`session_stop`). 에이전트 프로그램
자체를 닫으면 숨은 데스크탑은 끝나지만, 사용자가 조작 중이거나 와 달라는 요청을 받은 Windows Sandbox는 그대로 열려 있어
사용자가 다 쓰고 닫으면 됩니다. doppeldesk는 자기가 띄운 Windows Sandbox만 닫고, 사용자가 연 Sandbox는 건드리지 않습니다.

열린 세션이 없으면 창은 거기에 무엇이 나타날지와 Claude Code, Codex에 doppeldesk가 등록되어 있는지 보여 줍니다
(`~/.claude.json`과 `~/.codex/config.toml`에서 doppeldesk 항목을 찾고, 그 밖의 것은 남기지 않음). 세션의 데스크탑이
응답하지 않으면 마지막 화면이 흐리게 남아 있다가, 다시 응답하거나 세션이 없어지면 사라집니다.

숨은 데스크탑에는 바탕화면이 없어서 창이 에이전트 창들 뒤에 바탕을 그립니다: 다른 것을 고르기 전까지는 doppeldesk의 그림
(마스코트 펠)입니다. 머리줄 오른쪽의 "..." 버튼은 설정을 엽니다: 카메라가 혼자 에이전트를 따라갈지(꺼도 휠 확대는 됨),
그리고 바탕: Windows 바탕화면("자동"), 펠, Windows 11에 딸려 오는 그림 중 하나, 고른 그림 파일, 단색, 또는 없음
(에이전트 데스크탑 그대로). 창 자체의 부분들은 그 바탕의 옅은 색을 띱니다. 바탕은 이 창에서만 그려지고 에이전트의
스크린샷에는 절대 들어가지 않습니다. 두 선택은 저장됩니다(HKCU\Software\doppeldesk, `WatchCamera`와 `WatchBackdrop`).

창에서 나타나고 사라지는 것은 잠깐에 걸쳐 그렇게 합니다: 세션 화면은 한 줄에서 펼쳐지고, 기록은 미끄러져 들어오며, 기록의 새
줄은 밝아지고, 포인터는 에이전트가 동작하는 곳으로 미끄러집니다. Windows 설정에서 "애니메이션 효과"를 끄면 그중 아무것도
움직이지 않습니다.

창 대신 터미널 안에서 보려면(같은 Ctrl+] 조작으로):

```
doppel view
```

에이전트가 세션을 연 동안 Windows Terminal 1.22 이상(또는 Sixel을 지원하는 터미널)에서 실행하세요: 에이전트의 데스크탑이
터미널에 나타나 따라가고, 새 그림은 뭔가 바뀌었을 때만 나옵니다(초당 최대 4장). `q`로 끝냅니다. 지켜보기로만 시작합니다.
<b>Ctrl+]</b>로 조작을 잡습니다: 클릭(왼쪽, 오른쪽, 가운데), 끌기, 휠, 키가 에이전트 데스크탑으로 갑니다(클릭이나 끌기는 버튼을
놓을 때 보냄). Ctrl+]를 다시 누를 때까지입니다. 상태 줄이 어느 모드인지 말하고, 에이전트가 사용자에게 요청하는 것을
보여 줍니다. 조작하는 동안 에이전트는 `doppel watch`에서처럼 멈춥니다. 색이 216개로 줄어서 따라가며 보는 용도이고, 작은
글씨를 읽는 용도는 아닙니다. 에이전트 자신의 스크린샷은 원래 화질의 JPEG입니다.

창을 열지 않고 에이전트들을 지켜보려면:

```
doppel tray
```

를 실행하면 알림 영역에 아이콘이 생깁니다. 아이콘 색이 상황을 말합니다: 일하는 동안은 마지막으로 동작한 에이전트의 색,
조용해지면 밝은 청록, 세션을 가진 에이전트가 없으면 회색 윤곽입니다. 클릭하면 `doppel watch` 창이 열립니다(또는 앞으로
나옴). 메뉴는 창처럼 어둡고, 맨 위에 세션마다 에이전트, 하는 일, 백엔드, 마지막 동작이 언제였는지(또는 사용자를
기다리는지, 사용자가 조작 중인지)가 나오며, 세션을 고르면 창이 열립니다(창은 세션을 알아서 따라감). 그 아래에 새 세션 알림과 Windows
시작 때 트레이 켜기 스위치(사용자 Run 키 아래 `doppeldesk` 항목), 그리고 깔렸는지·이 버전 것인지가 함께 나오는 "Claude
Code용 스킬 설치 (선택)"이 있습니다(고를 때만, 스킬이 없을 때만 `~/.claude/skills`에 설치. 이미 있으면 다른
버전이어도 그대로 두고 `doppel skill install`을 안내함). 세션은
에이전트의 MCP 서버 것이라 트레이는 지켜보기만 하고 세션을 멈추지 않습니다. 트레이의 끝내기는 보기 창도 닫습니다(`doppel watch`로
따로 띄운 창도, 조작 중이면 창의 닫기 단추처럼 돌려줌). 에이전트 세션은 그대로 돕니다. 에이전트가 사용자를 부르면 아이콘이 그 색을 띠고
알림이 필요한 것을 말합니다. 새 세션 알림을 꺼 둬도 그렇습니다. Windows 11은 새 아이콘을 처음에 "숨겨진 아이콘 표시" 화살표
뒤에 둡니다: 작업 표시줄로 끌어 놓거나, 설정 > 개인 설정 > 작업 표시줄 > 기타 시스템 트레이 아이콘에서 켜세요.

탐색기에서 `doppel.exe`를 열면(인자 없이 더블클릭) 트레이와 창이 같이 뜹니다. 콘솔 창이 잠깐 보입니다. 터미널에서 인자
없이 치면 지금처럼 사용법이 나옵니다.

창과 트레이는 영어나 한국어로 말합니다: Windows 표시 언어가 한국어면 한국어, 다른 언어면 영어이고, 트레이 메뉴의
언어에서 다른 것을 고르면 그것을 씁니다(HKCU\Software\doppeldesk, `Language`에 저장). 이미 열려 있는 창은 다시 열 때까지 그 언어를
유지합니다.

</details>

<details>
<summary><b>도구</b>, <b>빌드</b>, <b>다른 클라이언트</b></summary>

### v1 도구

`session_start`, `session_stop`, `screenshot`, `click` (좌표, 또는 `ui_tree`의 `ref`로), `set_value`, `type_text`, `key`, `scroll`, `drag`, `launch`, `list_windows`, `window`, `ui_tree`, `wait_for`, `batch`, `clipboard_get`, `clipboard_set`, `hand_off`

암호 칸의 값은 어디에도 알리지 않습니다: `ui_tree`는 그런 칸을 `value=` 없이 `password`로 보여 주고(비었는지도, 길이도
알리지 않음), `type_text`나 `set_value` 뒤에 읽은 것을 말하는 답도 없습니다. `screenshot`은 화면에 보이는 대로(점들)
보여 줍니다. 프로그램이 암호 칸이라고 말하지 않는 칸(UI Automation의 IsPassword, 또는 Win32 입력칸의 ES_PASSWORD
스타일)은 암호 칸으로 알아보지 못합니다: 그 칸이 내주는 것(글자마다 점 하나 같은 것)이 값으로 보입니다. 에이전트가 친
글자(`type_text`)나 칸에 넣은 값(`set_value`)은 어떤 칸이든 `doppel watch`가 읽는 파일에 없습니다: 상태 줄은 글자를
쳤다는 것, 또는 어느 칸에 넣었는지만 말합니다. 숨기는 것은 암호 칸의 값 자체와 친 글자입니다. 앱이 그 값을 스스로 알리는
다른 것(컨트롤 이름, automation id, 도움말, 창 제목)에 넣는 경우는 여기에 들지 않습니다: 그것들은 그대로 알립니다(답,
`doppel watch`의 기록, 최소화한 창 목록에서).

### 구성

```
crates/doppel         MCP 서버(stdio) + CLI          -> doppel.exe
crates/doppel-guest   에이전트 데스크탑의 도우미      -> doppel.exe에 들어감(`doppel guest`)
crates/doppel-proto   둘이 같이 쓰는 mailbox 프로토콜
scripts/smoke.py      빌드된 바이너리의 처음부터 끝까지 확인(샌드박스 필요 없음)
scripts/mcp_*.py      MCP를 거친 처음부터 끝까지 확인(mcp_tools.py [hidden], mcp_apps.py; Pillow 필요)
scripts/view_frames.py   터미널 없이 보는 viewer의 프레임
scripts/view_control.py  의사 콘솔(ConPTY) 안에서 doppel view로 조작
scripts/watch_control.py doppel watch 창에서 조작
scripts/handoff.py       에이전트와 사용자가 차례를 주고받기(hand_off, hold, 돌려주기), 대역 viewer로
scripts/caret.py         사람이 조작하는 동안 창 보기에 알리는 캐럿 자리(WinForms, Edge)
scripts/tray.py          트레이 아이콘: 메뉴, 클릭하면 viewer 열기, 끝내기
scripts/viewers_both.py  한 세션에 두 종류의 viewer 여러 개
scripts/mcp_dialog.py    MCP로 조작하는 다른 이름으로 저장 대화상자
scripts/soak.py          섞인 동작 N개, 누수 지켜보기
scripts/install_test.ps1 install.ps1: PATH 편집, 그리고 릴리스의 doppel.exe로 설치(사용자의 것은 건드리지 않음)
```

### 빌드

Rust(stable, MSVC 대상)와 Visual Studio Build Tools가 필요합니다.

```
cargo build --release
cargo test
python scripts/smoke.py release
```

MCP 클라이언트에서 쓰기: 명령 `doppel.exe`, 인자 `mcp`. Claude Code에서, 보기-동작-확인 순서와 백엔드마다의 한계를
가르치는 에이전트 스킬과 함께:

```
claude mcp add -s user doppeldesk -- "C:\path\to\doppel.exe" mcp
doppel skill install
```

(`doppel.exe register`가 첫 줄을, 실행한 그 exe로 출력합니다.)

`doppel skill install`은 이미 있는 스킬(이전 버전이거나 손으로 고친 것)을 이 버전 것으로 바꾸고, 있던 것은 옆에
`SKILL.md.bak`(그 이름이 있으면 `SKILL.md.bak-<날짜>-<시각>`)으로 남겨 둡니다. `doppel skill install --dir <folder>`는
다른 에이전트의 스킬 폴더에 스킬을 넣고, `doppel skill`은 스킬을 출력합니다.
같은 파일이 여기의 `skills/doppeldesk/SKILL.md`이고, doppel.exe에 들어 있습니다.

### 다른 클라이언트

로컬(stdio) 서버를 시작하는 MCP 클라이언트라면 무엇이든 쓸 수 있습니다. 아래 클라이언트가 서버를 어디에 두는지와, 그에 관한
각자의 문서:

| 클라이언트 | 서버를 적는 곳 | 그쪽 문서 |
|---|---|---|
| Codex | `codex mcp add doppeldesk -- "C:\path\to\doppel.exe" mcp` | [MCP](https://developers.openai.com/codex/mcp) |
| Cursor (에디터와 CLI) | 프로젝트의 `.cursor/mcp.json` 또는 `~/.cursor/mcp.json`, 형식 A | [MCP](https://cursor.com/docs/cli/mcp), [permissions](https://cursor.com/docs/cli/reference/permissions), [parameters](https://cursor.com/docs/cli/reference/parameters) |
| GitHub Copilot CLI | `~/.copilot/mcp-config.json`, 형식 A에 `"type": "local", "tools": ["*"]` 추가 | [MCP servers](https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-mcp-servers) |
| Antigravity CLI | `agy mcp add doppeldesk "C:\path\to\doppel.exe" mcp` | [MCP](https://antigravity.google/docs/mcp) |
| Pi (0.99 이상) | Pi에 신뢰하라고 한 프로젝트의 `.pi/mcp.json`, 또는 `~/.pi/agent/mcp.json`, 형식 A | [mcp.md](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/mcp.md) |
| OpenCode | `opencode.jsonc`, 형식 B | [MCP servers](https://opencode.ai/docs/mcp-servers/) |
| Hermes Agent | `config.yaml` (Windows에서는 `%LOCALAPPDATA%\hermes`), 형식 C | [MCP](https://hermes-agent.nousresearch.com/docs/user-guide/features/mcp) |
| Kiro CLI | 작업 공간의 `.kiro/settings/mcp.json`, 형식 A | [MCP](https://kiro.dev/docs/mcp/), [headless mode](https://kiro.dev/docs/cli/headless/) |

형식 A (JSON):

```json
{ "mcpServers": { "doppeldesk": { "command": "C:/path/to/doppel.exe", "args": ["mcp"] } } }
```

형식 B (OpenCode):

```json
{ "mcp": { "doppeldesk": { "type": "local", "command": ["C:/path/to/doppel.exe", "mcp"], "enabled": true } } }
```

형식 C (Hermes, YAML):

```yaml
mcp_servers:
  doppeldesk:
    command: C:\path\to\doppel.exe
    args: [mcp]
```

대부분은 MCP 서버의 도구를 쓰기 전에 묻고, 물을 사람 없이 실행하면(`codex exec`, `agent -p`, `copilot -p`, `agy -p`,
`kiro-cli chat --no-interactive`) 미리 허락하지 않은 것을 거절합니다. 무엇을 허락할지, 그리고 허락하는 방법마다 doppeldesk
말고 무엇이 같이 열리는지는 위 각자의 문서에 있습니다.

2026년 11월 28일 숨은 데스크탑에서 실행한 것: 클라이언트마다 작업 하나, 그 작업용으로 만든 빈 폴더에서. 세션을 시작하고,
문자표를 열고, 창 목록을 보고, 스크린샷을 찍어 무엇이 있는지 말하고, 컨트롤을 읽고, 문자 하나와 선택 버튼을 클릭하고, 칸을
다시 읽고, 세션을 멈춤.

| 클라이언트 | 버전 | 모델 | 도구 호출 | 실패 | 시간 | 실행 방법(각자 함께 받는 작업 글은 뺌) |
|---|---|---|---|---|---|---|
| Codex | 0.172.0 | 기본값 | 9 | 0 | 36 s | `codex exec -c mcp_servers.doppeldesk.default_tools_approval_mode="approve"` |
| Cursor CLI | 2026.11.22 | "Auto" | 9 | 0 | 50 s | `agent mcp enable doppeldesk`로 서버 승인(한 번), 폴더의 `.cursor/cli.json`에 `Mcp(doppeldesk:*)`로 도구 허용, 그다음 `agent -p --trust` |
| GitHub Copilot CLI | 1.0.117 | 기본값 | 11 | 0 | 51 s | `copilot -p --allow-tool doppeldesk --additional-mcp-config`와 형식 A 파일 경로 앞에 `@`, 둘을 따옴표로 묶은 인자 하나로: PowerShell에서는 `'@path'`, cmd에서는 `"@path"` |
| Antigravity CLI | 1.5.18 | 기본값 | 9 | 0 | 124 s | `agy -p --settings file`, 그 파일이 `mcp(doppeldesk/*)` 허용 |
| Pi | 1.5.2 | claude-opus-4-8 | 11 | 1 | 65 s | `pi -p --approve` |
| OpenCode | 2.3.0 | claude-opus-4-8 | 11 | 2 | 50 s | `opencode run --standalone -m anthropic/claude-opus-4-8` |
| Hermes Agent | 0.23.5 | claude-opus-5-5 | 12 | 2 | 121 s | `hermes chat -Q -q` |
| Kiro CLI | 3.7.0 | 기본값 | 9 | 0 | 56 s | `kiro-cli chat --no-interactive --trust-tools=` 도구 18개를 `@doppeldesk/<tool>`로 |

실패한 호출 다섯은 에이전트 자신의 것이었고, 각각 다음 호출에서 바로잡혔습니다: 넷은 한국어 Windows에서 "문자표"인 창을 영어
이름 "Character Map"으로 찾았고(그런 제목의 창이 없다는 답과, `wait_for`라면 마지막으로 본 창 제목들이 나옴), 하나는
`launch`에 `command` 대신 `path`를 줬습니다. 모든 실행에서 칸은 제대로 다시 읽혔습니다. 스크린샷에는 그림을 받는 모델이
필요합니다: OpenCode는 처음 시작한 무료 모델로 컨트롤만 가지고 작업을 했고 "Cannot read image (this model does not
support image input)"라고 했습니다. 그 폴더에서 `opencode mcp list`는 "No MCP servers configured"라고 했지만 실행은
`opencode.jsonc`의 서버를 썼습니다. 각자 짧은 작업 하나라서, 도구에 닿고 그림을 읽는다는 것만 말하고 각 에이전트가 더 긴
일을 얼마나 잘하는지는 말하지 않습니다.

릴리스(doppel.exe와 그 .sha256 파일, THIRD-PARTY-NOTICES.txt)를 `dist/`에:

```
python scripts/package.py
```

GitHub Actions(`.github/workflows/build.yml`)가 push와 pull request마다 clippy, 단위 시험, 같은 패키징을 돌리고 그
결과를 artifact로 남깁니다. `Cargo.toml`과 맞는 태그 `v<version>`을 push하면 doppel.exe, 그 `.sha256`,
THIRD-PARTY-NOTICES.txt가 든 GitHub 릴리스가 나갑니다.

</details>

## 라이선스

MIT, [LICENSE](LICENSE)를 보세요.
