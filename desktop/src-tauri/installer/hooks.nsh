; Steps added to Tauri's installer. See "Installer" in docs/ARCHITECTURE.md.

!define FIREWALL_RULE "Frequency microphone (UDP)"
!define CABLE_SERVICE "SYSTEM\CurrentControlSet\Services\VBAudioVACMME"

; Leaves "" in $0 when the VB-CABLE driver is not registered. The installer is a
; 32-bit program, so it has to ask for the 64-bit registry.
!macro FREQUENCY_FIND_CABLE
  SetRegView 64
  ClearErrors
  ReadRegStr $0 HKLM "${CABLE_SERVICE}" "ImagePath"
  SetRegView lastused
!macroend

!macro FREQUENCY_REMOVE_FIREWALL_RULE
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name="${FIREWALL_RULE}"'
  Pop $0
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Only this program, only its port, only from the local network, and only on
  ; networks marked as private.
  !insertmacro FREQUENCY_REMOVE_FIREWALL_RULE
  nsExec::Exec '"$SYSDIR\netsh.exe" advfirewall firewall add rule name="${FIREWALL_RULE}" dir=in action=allow program="$INSTDIR\${MAINBINARYNAME}.exe" protocol=UDP localport=47800 remoteip=localsubnet profile=private enable=yes'
  Pop $0

  ${If} $UpdateMode <> 1
    !insertmacro FREQUENCY_FIND_CABLE
    ${If} $0 == ""
      ${If} $LANGUAGE = 1033
        StrCpy $1 "Frequency needs VB-CABLE, a virtual microphone cable by VB-Audio. It is donationware: if you find it useful, you can support its author at www.vb-cable.com. Frequency will try to show its microphone to other programs as “Frequency”. You can undo that in Settings.$\r$\n$\r$\nInstall VB-CABLE now?$\r$\n$\r$\nIf you stop hearing sound afterwards, choose your speakers again in the Windows sound settings."
      ${Else}
        StrCpy $1 "Frequency necesita VB-CABLE, un cable de micrófono virtual de VB-Audio. Es donationware: si te resulta útil, puedes apoyar a su autor en www.vb-cable.com. Frequency intentará mostrar su micrófono a los demás programas como «Frequency». Puedes deshacerlo en Ajustes.$\r$\n$\r$\n¿Instalar VB-CABLE ahora?$\r$\n$\r$\nSi después dejas de oír el sonido, vuelve a elegir tus altavoces en la configuración de sonido de Windows."
      ${EndIf}
      MessageBox MB_YESNO|MB_ICONQUESTION "$1" /SD IDYES IDNO frequency_cable_done

      DetailPrint "VB-CABLE (VB-Audio, www.vb-cable.com)"
      ; Its setup looks for the driver files in the current folder.
      SetOutPath "$INSTDIR\vbcable"
      ; The vendor does not document these switches, so only the result counts.
      ExecWait '"$INSTDIR\vbcable\VBCABLE_Setup_x64.exe" -i -h'
      !insertmacro FREQUENCY_FIND_CABLE
      ${If} $0 == ""
        ${IfNot} ${Silent}
          ExecWait '"$INSTDIR\vbcable\VBCABLE_Setup_x64.exe"'
          !insertmacro FREQUENCY_FIND_CABLE
        ${EndIf}
      ${EndIf}
      SetOutPath "$INSTDIR"
      ${If} $0 != ""
        ; The last page then offers to restart now or later.
        SetRebootFlag true
      ${EndIf}
      frequency_cable_done:
    ${EndIf}
  ${EndIf}

  ; Also after an update, and with a cable that was already there. Does nothing if
  ; the original name was asked for in Settings. Before a restart the device may
  ; not exist yet, and then Settings offers the same.
  !insertmacro FREQUENCY_FIND_CABLE
  ${If} $0 != ""
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --microphone-name=install'
  ${EndIf}
!macroend

; While the program is still there. Leaves alone a name it did not set.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --microphone-name=uninstall'
  ${EndIf}
!macroend

; VB-CABLE stays: other programs may be using it.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    !insertmacro FREQUENCY_REMOVE_FIREWALL_RULE
  ${EndIf}
!macroend
