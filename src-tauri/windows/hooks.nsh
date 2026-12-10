; 安装器钩子：安装目录里的后台进程必须先收掉。
;
; 背景：安装目录里跑着两个后台进程，Windows 不允许覆盖或删除被占用的 exe。
; 1. 升级：新版安装包要覆盖 tomato-router.exe，旧版还在跑，NSIS 直接报
;    「无法打开要写入的文件」。1.0.0 → 1.0.1 的自动更新就是这么挂的。
; 2. 卸载：模板的 `Delete` 静默失败，安装目录留下一个 9 MB 的孤儿文件。
; tomato-agent 的子进程同理（会话没结束就升级/卸载）。
;
; v1.0.2 起托管实例绑了 `--parent-pid`，Desk 正常退出就会带走 Router，多数情况
; 下这里无事可做。但两种情况仍然需要它：用户自己起的外部 Router（Desk 只是附着，
; 不负责关），以及从 1.0.0 / 1.0.1 升上来的旧进程——那些实例没绑父进程，会一直活着。
;
; 处理顺序：
; 1. Restart Manager 关停占用这两个文件的进程。它是系统能力，不需要额外 NSIS
;    插件，且只点名「正在使用该文件」的进程，不会误伤别的安装。
; 2. Restart Manager 对**没有窗口的控制台进程**不一定关得掉（它靠 WM_CLOSE），
;    所以按安装目录兜底强杀一次：只收 Path 落在 $INSTDIR 下的同名进程。
; 3. 等一下句柄释放，再让模板里的 File / Delete 正常执行。

!include "Win\RestartManager.nsh"

; 注意调用方式是 `!insertmacro` 而不是 `${RestartManager_ShutdownFile}`：
; 标准 NSIS 库（FileFunc 等）会用 `!define X \`!insertmacro ...\`` 给宏起 `${}` 简写，
; RestartManager.nsh 没有这一层，直接用 `${}` 会得到 "Invalid command"。

; 升级与卸载共用：两处都要在覆盖 / 删除文件之前把占用者收掉。
; 两个文件都不在（全新安装）就直接返回，不碰机器上其他同名进程。
;
; 函数体必须写成宏：卸载段只能 `Call un.*`，同一个函数名在安装段与卸载段各要一份，
; 直接共用一个 Function 会被 NSIS 判成
; "Call must be used with function names starting with \"un.\""。
!macro STOP_BUNDLED_PROCESSES
  ${IfNot} ${FileExists} "$INSTDIR\tomato-router.exe"
  ${AndIfNot} ${FileExists} "$INSTDIR\tomato-agent\tomato-agent.exe"
    Return
  ${EndIf}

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
!macroend

Function StopBundledProcesses
  !insertmacro STOP_BUNDLED_PROCESSES
FunctionEnd

Function un.StopBundledProcesses
  !insertmacro STOP_BUNDLED_PROCESSES
FunctionEnd

; 升级：模板在 Section Install 的开头、写任何文件之前插入这个宏。
!macro NSIS_HOOK_PREINSTALL
  Call StopBundledProcesses
!macroend

; 卸载：模板在删除文件之前插入这个宏。
!macro NSIS_HOOK_PREUNINSTALL
  Call un.StopBundledProcesses
!macroend
