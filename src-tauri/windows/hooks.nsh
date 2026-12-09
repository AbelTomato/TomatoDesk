; 安装器钩子。目前只有一条：卸载前收掉仍在安装目录里跑的后台进程。
;
; 背景：网关（tomato-router）按设计**不随 Desk 退出**——Codex Desktop 也连 8787，
; 应用一关就断流。代价是用户可能没关网关就直接卸载：此时 tomato-router.exe 被
; 占用，模板生成的 `Delete` 会静默失败，安装目录留下一个 9 MB 的孤儿文件。
; tomato-agent 的子进程同理（会话没结束就卸载）。
;
; 处理顺序：
; 1. Restart Manager 关停占用这两个文件的进程。它是系统能力，不需要额外 NSIS
;    插件，且只点名「正在使用该文件」的进程，不会误伤别的安装。
; 2. Restart Manager 对**没有窗口的控制台进程**不一定关得掉（它靠 WM_CLOSE），
;    所以按安装目录兜底强杀一次：只收 Path 落在 $INSTDIR 下的同名进程。
; 3. 等一下句柄释放，再让模板里的 Delete 正常执行。

!include "Win\RestartManager.nsh"

; 注意调用方式是 `!insertmacro` 而不是 `${RestartManager_ShutdownFile}`：
; 标准 NSIS 库（FileFunc 等）会用 `!define X \`!insertmacro ...\`` 给宏起 `${}` 简写，
; RestartManager.nsh 没有这一层，直接用 `${}` 会得到 "Invalid command"。

!macro NSIS_HOOK_PREUNINSTALL
  ${If} ${FileExists} "$INSTDIR\tomato-router.exe"
  ${OrIf} ${FileExists} "$INSTDIR\tomato-agent\tomato-agent.exe"
    DetailPrint "Stopping TomatoDesk background processes"
    ${If} ${FileExists} "$INSTDIR\tomato-router.exe"
      !insertmacro RestartManager_ShutdownFile "$INSTDIR\tomato-router.exe" $0
    ${EndIf}
    ${If} ${FileExists} "$INSTDIR\tomato-agent\tomato-agent.exe"
      !insertmacro RestartManager_ShutdownFile "$INSTDIR\tomato-agent\tomato-agent.exe" $0
    ${EndIf}
    Sleep 600

    nsExec::ExecToLog `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "Get-Process -Name tomato-router,tomato-agent -ErrorAction SilentlyContinue | Where-Object { $$_.Path -like '$INSTDIR*' } | Stop-Process -Force"`
    Pop $0
    Sleep 600
  ${EndIf}
!macroend
