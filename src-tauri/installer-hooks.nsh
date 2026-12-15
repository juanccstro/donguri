; Before the files go: take our hooks out of Claude Code, Codex and Cursor, or
; they would keep calling a program that is no longer there.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    nsExec::Exec '"$INSTDIR\donguri-aviso.exe" --quitar ${BUNDLEID}'
    Pop $0
  ${EndIf}
!macroend
