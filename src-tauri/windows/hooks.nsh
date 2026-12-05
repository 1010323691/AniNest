; Tauri NSIS 安装钩子（tauri.conf.json → bundle.windows.nsis.installerHooks）

!macro NSIS_HOOK_POSTINSTALL
  ; 覆盖安装（含应用内自动更新）后 exe 路径不变，Windows 会继续用图标缓存里的旧图标，
  ; 任务栏、开始菜单、桌面快捷方式都不换。这里通知资源管理器刷新图标缓存。
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0x1000, p 0, p 0)'
  nsExec::Exec '"$SYSDIR\ie4uinit.exe" -show'
  Pop $0
!macroend
