; Al desinstalar se quita lo que los avisos dejaron en el registro (src/avisos/windows.rs).
; Al actualizar no: la app lo vuelve a escribir al abrirse, pero podría no abrirse enseguida.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegKey HKCU "Software\Classes\branchboard"
    DeleteRegKey HKCU "Software\Classes\AppUserModelId\com.branchboard.app"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "BranchBoard"
  ${EndIf}
!macroend
