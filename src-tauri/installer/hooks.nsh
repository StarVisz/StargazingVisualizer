; Der Index mit Notizen, Namen, Standorten und Merkliste liegt in %LOCALAPPDATA%\StargazingVisualizer. Das Häkchen „App-Daten
; löschen“ im Deinstallierer entfernt ihn mit. Das soll niemand aus Versehen tun.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
    MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "Mit den App-Daten gehen auch deine Notizen, Standorte, Zielzeiten und die Merkliste verloren. Deine Fotos und Aufnahmen bleiben in jedem Fall.$\r$\n$\r$\nApp-Daten wirklich löschen?" /SD IDNO IDYES daten_loeschen
      StrCpy $DeleteAppDataCheckboxState 0
    daten_loeschen:
  ${EndIf}
!macroend
