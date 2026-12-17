<p align="center"><img src="docs/icons/final/rift.svg" width="96" alt="Rift-Logo"></p>

<h1 align="center">Rift</h1>

<p align="center"><b>Ein nativer Verbindungsmanager für Windows 11: SSH, SFTP, FTP/FTPS, RDP und lokale Shells.</b><br>
Auf der GPU gezeichnet, in Rust geschrieben. Eine kleine exe, kein Electron, keine Cloud.</p>

<p align="center">
  <a href="https://github.com/MinecollYT/rift/releases"><img src="https://img.shields.io/github/v/release/MinecollYT/rift?label=release&color=7c3aed" alt="Neuestes Release"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-7c3aed" alt="Windows 11 x64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-PolyForm%20Strict%201.0.0-7c3aed" alt="Lizenz: PolyForm Strict 1.0.0"></a>
</p>

<p align="center"><a href="README.md">English</a> · <b>Deutsch</b> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.ru.md">Русский</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/de/hero-light.png">
  <img src="docs/screenshots/de/hero.png" alt="Rift-Hauptfenster: Verbindungsordner in der Seitenleiste mit Server-Widgets darunter, drei Tabs, der aktive geteilt in ein SSH-Terminal mit fastfetch und den SFTP-Dateibereich desselben Servers">
</picture>

<div align="center">

### Download

**[Rift-Setup.exe aus dem neuesten Release](https://github.com/MinecollYT/rift/releases/latest)** · Windows 11 x64 · Installation pro Benutzer, ohne Adminrechte

</div>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>~260 ms</h3>Kaltstart bis zum ersten Bild<br><sub>mit 500 Verbindungen in 20 Ordnern</sub></td>
    <td align="center" width="25%"><h3>~435 ms</h3>Schlüssel-Login bei 50 ms Latenz<br><sub>OpenSSH für Windows: ~540 ms</sub></td>
    <td align="center" width="25%"><h3>0</h3>Geheimnisse in Konfigdateien<br><sub>nur in der Windows-Anmeldeinformationsverwaltung</sub></td>
    <td align="center" width="25%"><h3>0</h3>Telemetrie, Konten<br>oder Cloud<br><sub>nur eine Update-Prüfung, abschaltbar</sub></td>
  </tr>
</table>

## Warum Rift

- **Ein Fenster für jeden Weg auf eine Maschine.** SSH-Terminals, SFTP- und FTP-Dateibereiche,
  RDP-Desktops, lokale Shells und kleine Netzwerk-Werkzeuge, nebeneinander in Tabs und Splits.
- **Rift ist schnell, und das messbar.** Rund 260 ms bis zum ersten Bild mit 500 Verbindungen, und
  ein Schlüssel-Login ist bei 50 ms Latenz etwa 100 ms schneller als OpenSSH. Siehe
  [Performance](#performance).
- **Geheimnisse liegen da, wo Windows sie ablegt.** Passwörter, Passphrasen und importierte Schlüssel
  liegen in der Windows-Anmeldeinformationsverwaltung. In der Konfiguration stehen Hostnamen, keine
  Zugangsdaten.
- **Bei Host-Keys ist Rift streng.** Unbekannte Schlüssel siehst du, bevor du ihnen vertraust,
  geänderte Schlüssel blockieren die Verbindung. Abschalten lässt sich das nicht.
- **Rift passt zu den Werkzeugen, die du schon kennst.** Import aus `~/.ssh/config`, PuTTY,
  MobaXterm, WinSCP und XPipe, dazu Tastenkürzel-Vorlagen von Windows Terminal, MobaXterm, Royal TS,
  PuTTY oder tmux.

## Funktionen

<table>
  <tr>
    <td width="50%" valign="top"><a href="docs/animations/connect-hostkey.gif"><img src="docs/screenshots/de/connect.png" alt="web-01 wird geöffnet: der Dialog für einen unbekannten Host-Key zeigt den SHA256-Fingerabdruck von 127.0.0.2:22 mit Abbrechen und Vertrauen und verbinden"></a><br><b>Verbinden</b><br>Der Tab öffnet sich mit demselben Klick; bei einem unbekannten Host-Key kommt zuerst sein Fingerabdruck. <a href="docs/animations/connect-hostkey.gif">Animation ansehen</a>.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/de/connection-editor.png" alt="Verbindungseditor für web-02: Protokoll SSH mit kurzem Hinweis, Host, Port, gespeicherte Identität, Ordner, Farbmarkierung und Symbol, Jump-Host bastion und eine lokale Portweiterleitung von 8080 auf 127.0.0.1:80"><br><b>Verbindungseditor</b><br>SSH, SFTP, FTP, FTPS und RDP, mit Jump-Hosts und Portweiterleitungen.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/de/shell-gutter.png" alt="Terminal mit einem farbigen Balken links neben jedem Befehl: grün für ls, git pull, uptime und df, rot für cat /etc/shadow, das mit Permission denied fehlschlug"><br><b>Befehlsblöcke</b><br>Grüner Balken bei Erfolg, roter bei einem Fehler; Exit-Code und Dauer beim Darüberfahren.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/de/shell-sticky.png" alt="In der langen Ausgabe von journalctl gescrollt, die Befehlszeile bleibt oben angeheftet, rechts Exit 0"><br><b>Angehefteter Befehlskopf</b><br>Der Befehl bleibt oben stehen, während du durch seine Ausgabe scrollst.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/de/shell-history.png" alt="Befehlsverlauf über dem Terminal mit journalctl -u nginx -n 80, df -h, uptime, cat /etc/shadow, git pull und ls -la und dem Hinweis, dass Enter einfügt und Umschalt+Enter ausführt"><br><b>Befehlsverlauf</b><br>Strg+Umschalt+R listet frühere Befehle; Enter fügt ein, Umschalt+Enter führt aus.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/de/file-permissions-light.png" alt="Helles Design: SFTP-Tab der Verbindung shop files in /var/www/shop mit den Spalten Größe, Geändert, Rechte, Besitzer und Gruppe, dazu der Rechte-Dialog für deploy.sh mit oktal 750, Kästchen für Lesen, Schreiben und Ausführen sowie Auswahllisten für Besitzer und Gruppe"><br><b>Dateibereich</b><br>SFTP, FTP und FTPS neben dem Terminal oder in einem eigenen Tab.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/de/rdp.png" alt="RDP-Tab für office-pc, der nach Benutzername und Passwort fragt, mit Abbrechen und Verbinden"><br><b>Remotedesktop</b><br>Rifts eigener RDP-Client; das Serverzertifikat wird wie ein Host-Key geprüft.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/de/docking.png" alt="Der Terminalbereich von web-01 wird über den Dateibereich gezogen; die rechte Hälfte des Zielbereichs ist als Ablagezone hervorgehoben"><br><b>Andocken</b><br>Tabs und Bereiche an jede Seite eines Bereichs ziehen oder in ein eigenes Fenster.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/de/key-manager.png" alt="Einstellungen > Identitäten: die Identität deploy key und die Liste der SSH-Schlüssel, einer davon aufgeklappt: Typ, Kommentar, SHA256- und MD5-Fingerabdruck, Datei, Randomart und Schaltflächen zum Kopieren, Speichern als RFC 4716 oder PuTTY, Passphrase oder Kommentar ändern, zum Agent hinzufügen und auf einen Server kopieren"><br><b>Schlüsselverwaltung</b><br>Jeder Schlüssel mit Fingerabdrücken und Randomart; erzeugen, umwandeln, auf einen Server kopieren.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/de/macro-confirm.png" alt="Bestätigungsdialog für das Makro Restart nginx, das in web-01 und web-02 getippt wird, beide Zeilen mit einem Enter-Zeichen am Ende, mit Abbrechen und Ausführen"><br><b>Makros</b><br>Gespeicherte Befehle für eine oder mehrere Sitzungen, vor dem Ausführen genau angezeigt.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/de/settings-widgets.png" alt="Einstellungen > Widgets: CPU 2 s, RAM 10 s, Datenträger 1 min, Last 10 s, Netzwerk 2 s, Laufzeit 1 min und System 5 min, jeweils mit Ort (Seitenleiste oder Statusleiste), Schalter und Pfeilen zum Umsortieren"><br><b>Server-Widgets</b><br>CPU, RAM, Datenträger, Netzwerk und mehr, gelesen über die offene SSH-Verbindung.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/de/import-preview.png" alt="Vorschau für den Import aus MobaXterm: vier Sitzungen (SSH, RDP, FTP und eine in Work / Lab) werden importiert, eine VNC-Sitzung wird übersprungen, weil Rift kein VNC kann; gespeicherte Passwörter werden nicht übernommen"><br><b>Import</b><br>Aus ssh config, PuTTY, MobaXterm, WinSCP und XPipe, mit Vorschau.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/de/command-palette.png" alt="Befehlspalette über dem Hauptfenster mit Verbinden-Einträgen für jede gespeicherte Verbindung samt Host und Einträgen zum Verbinden im Split rechts"><br><b>Befehlspalette</b><br>Unscharfe Suche über Verbindungen, Makros, Tab-Aktionen und Einstellungen.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/de/welcome.png" alt="Willkommensseite, Ansicht Anpassen: woher du kommst (Windows Terminal), Verbindungen aus ~/.ssh/config importieren, Sprache, Design, Akzentfarbe, Terminal-Schrift und Schriftgröße mit Live-Vorschau"><br><b>Willkommensseite</b><br>Wähle das Werkzeug, von dem du kommst, und Rift übernimmt dessen Tastenkürzel und Kopieren und Einfügen.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/de/tools-port-check.png" alt="Werkzeuge-Tab, Port-Check von 127.0.0.2 für 22, 80, 443, 3306, 5432 und 8080: 22 offen (ssh), die anderen geschlossen"><br><b>Port-Check</b><br>Listen und Bereiche, offen, geschlossen und gefiltert, mit Dienstnamen.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/de/tools-passphrase.png" alt="Passwort-Generator im Passphrasen-Modus: sechs großgeschriebene Wörter mit einer Ziffer, etwa 68 Bit Entropie"><br><b>Passwort- und Passphrasen-Generator</b><br>Die Zwischenablage wird nach 30 s wieder geleert (einstellbar).</td>
  </tr>
</table>

- **Verbindungen**: SSH, SFTP, FTP, FTPS und RDP in Ordnern mit Farbmarkierungen und Symbolen,
  sortiert nach Name oder per Drag and Drop, verkettete Jump-Hosts, lokale, entfernte und
  SOCKS5-Portweiterleitungen.
- **Terminal**: Tabs und Splits, Truecolor, Suche im Verlauf, Hervorhebungsregeln, Sitzungsprotokolle
  und lokale Shells (PowerShell, cmd, WSL).
- **Shell-Integration**: Befehlsblöcke über OSC 133, Sprung zwischen Prompts, eine Benachrichtigung,
  wenn ein langer Befehl fertig ist.
- **Dateien**: SFTP-, FTP- und FTPS-Bereiche mit Übertragungswarteschlange, sicheren Uploads,
  Rechten, Bearbeiten im eigenen Editor und Folgen des Shell-Ordners.
- **Remotedesktop**: RDP mit TLS und NLA, an den Tab angepasst, volle Tastatur, Text-Zwischenablage
  in beide Richtungen.
- **Andocken und Fenster**: jeder Inhalt in jedem Bereich, per Ziehen teilen oder zusammenlegen,
  abreißbare Fenster.
- **Werkzeuge**: Port-Check, TCP- und ICMP-Ping, DNS-Abfrage, Passwort- und Passphrasen-Generator.
- **Schlüssel und Identitäten**: wiederverwendbare Logins, eine Schlüsselverwaltung wie PuTTYgen,
  `.ppk`-Umwandlung, `ssh-copy-id`, Windows-OpenSSH-Agent oder Pageant, Agent-Weiterleitung auf
  Wunsch.
- **Makros**: pro Verbindung, Ordner oder global, mit Platzhaltern und optionaler Bestätigung.
- **Server-Widgets**: Werte von Linux-Servern in der Seitenleiste oder Statusleiste, auf dem Server
  muss nichts installiert werden.
- **Import und Teilen**: aus ssh config, PuTTY, MobaXterm, WinSCP und XPipe; Profilexport, auf
  Wunsch verschlüsselt.
- **Schnellverbindung und Tastenkürzel**: `user@host` aus einem Feld oder der Palette, `ssh://`-Links
  auf Wunsch, fünf Kürzel-Vorlagen, jede Taste neu belegbar.
- **Aussehen und Einstellungen**: hell, dunkel, Akzentfarbe, Mica, Acrylic oder ein Bild als
  Hintergrund, Profile, portabler Modus, zehn Sprachen.

[Alle Funktionen im Detail](#alle-funktionen) · [Standard-Tastenkürzel](#standard-tastenkürzel) · [Sicherheitsmodell](#sicherheitsmodell)

## Alle Funktionen

Zum Aufklappen auf einen Bereich klicken.

<details>
<summary><b>Verbindungen und Protokolle</b></summary>

- Verbindungstypen: **SSH** (Terminal), **SFTP** (nur Dateibereich), **FTP**, **FTPS** (explizit und
  implizit) und **RDP**. Lokale Shells öffnen sich über das +-Menü (siehe Terminal).
- Seitenleiste mit Ordnern und Unterordnern, Farbmarkierungen (9 Farben) und einem Suchfeld, das
  beim Tippen filtert und bei jedem Treffer den Ordnerpfad zeigt.
- Sortierung nach Name oder in eigener Reihenfolge: Verbindungen und Ordner über, unter oder in einen
  Ordner ziehen (Alt+Pfeil hoch/runter, „In Ordner verschieben...“ im Kontextmenü), mit Rückgängig in
  der Meldung. Die Reihenfolge wandert beim Profilexport mit.
- Beim Löschen einer Verbindung oder eines Ordners erscheint eine Meldung mit Rückgängig: der Eintrag
  kommt mit allen Einstellungen an derselben Stelle zurück, ein Ordner samt Inhalt, gespeicherte
  Passwörter und Passphrasen bleiben erhalten, bis die Meldung verschwunden ist.
- Symbole für Verbindungen und Ordner: rund 240 zur Auswahl (Lucide-Symbole plus Logos von
  Betriebssystemen und Diensten wie Debian, Proxmox, Docker oder PostgreSQL), auf Englisch und
  in der UI-Sprache durchsuchbar, in der Farbe der Markierung eingefärbt. Seitenleiste und Tabs zeigen sie an.
- Doppelklick oder Enter öffnet eine Verbindung in einem neuen Tab, Umschalt+Enter öffnet sie in
  einem Split neben dem aktuellen Bereich. „Alle öffnen“ auf einem Ordner öffnet jede Verbindung
  darin als Tab.
- Kontextmenü: öffnen, rechts daneben oder darunter öffnen, bearbeiten (F2), duplizieren, löschen
  (Entf), neue Verbindung, neuer Ordner, Ordner bearbeiten (Name und Symbol), Symbol ändern. Wird ein
  Ordner gelöscht, rückt sein Inhalt eine Ebene nach oben, keine Verbindung geht verloren.
- Felder einer Verbindung: Name, Host, Port, Zugangsdaten, Ordner, Farbmarkierung, Symbol, Notiz,
  Startbefehl (läuft nach dem Login), Keepalive-Intervall, Jump-Host, Portweiterleitungen,
  Agent-Weiterleitung und Modus der Shell-Integration. Der Editor zeigt pro Protokoll einen kurzen
  Hinweis und nur die Felder, die das Protokoll braucht.
- Jump-Hosts (ProxyJump), auch verkettet. Jeder Sprung prüft seinen eigenen Host-Key und meldet sich
  mit seiner eigenen Identität an. Ein gelöschter oder kaputter Jump-Host zeigt ein Warnsymbol mit
  dem Grund.
- Portweiterleitung pro Verbindung: lokal (`-L`), entfernt (`-R`) und dynamisch per SOCKS5 (`-D`).
- Der Tab öffnet sich mit demselben Klick und zeigt „Verbinde mit ...“, bis die Shell bereit ist.
  Eine fehlgeschlagene oder abgebrochene Sitzung zeigt den Grund mit Neu verbinden, Schließen und
  Verbindung bearbeiten.
- Optionale Erreichbarkeits-Punkte in der Seitenleiste (Einstellungen > Verbindungen > Werkzeuge).

</details>

<details>
<summary><b>Terminal</b></summary>

- Tabs und geteilte Bereiche in beliebiger Anordnung (rechts teilen, unten teilen), Fokus wechseln
  und Bereiche per Tastatur in der Größe ändern, Tab duplizieren, zu Tab 1 bis 8 springen.
- 256 Farben und Truecolor, breite und Nicht-ASCII-Zeichen (Umlaute, CJK, Emoji), Vollbildprogramme
  wie vim und htop, Scrollback, Zoom pro Bereich, Vollbild (F11).
- Suche in Ausgabe und Scrollback (Strg+Umschalt+F): Groß-/Kleinschreibung beachten, reguläre
  Ausdrücke, Trefferzahl, alle Treffer hervorgehoben.
- Kopieren und Einfügen wie in Windows Terminal (markieren, Strg+Umschalt+C / V, Strg+C ohne
  Markierung ist SIGINT, Kontextmenü) oder wie in PuTTY (Markieren kopiert, Rechtsklick fügt ein).
- Schriftart, Größe und Zeilenhöhe, Cursorform (Strich, Block, Unterstrich) und Blinken,
  Scrollback-Länge, Glocke (aus, Blitz, Ton).
- Hervorhebungsregeln: Wörter oder reguläre Ausdrücke in einer Farbe deiner Wahl (Vorlagen für
  Fehler, Warnung und OK). Nur Anzeige, Kopieren und Suche sehen den reinen Text.
- Sitzungsprotokolle wie in PuTTY: pro Verbindung oder für alle Sitzungen, Start und Stopp über das
  Kontextmenü des Tabs, als reiner Text (ohne Farben) oder roh. Rifts eigene Login-Abfragen landen
  nie im Protokoll, zurückgegebene Eingaben aber schon. Ein protokollierender Tab zeigt einen
  pulsierenden roten Punkt (ruhend, wenn Windows-Animationen aus sind; in einem Split auch im
  Bereichskopf), sein Tooltip nennt die Datei.
- Tabs mit lokalen Shells: PowerShell 7, Windows PowerShell, cmd, jede WSL-Distribution und eigene
  Profile (Programm, Argumente, Startordner, Umgebung). Strg+Umschalt+L öffnet die Standard-Shell;
  Splits, Suche, Hervorhebung und Kopieren/Einfügen funktionieren wie in SSH-Tabs.

</details>

<details>
<summary><b>Shell-Integration</b></summary>

Die Shell-Integration nutzt OSC 133, dieselben Markierungen wie VS Code, Windows Terminal und iTerm2,
und macht aus der Ausgabe Befehlsblöcke:

- Ein farbiger Balken links neben jedem Befehl (grün ok, rot Fehler), Exit-Code und Dauer beim
  Darüberfahren, ein Klick auf den Balken markiert die Ausgabe.
- Der Befehl bleibt oben angeheftet, während du durch seine lange Ausgabe scrollst; ein Klick
  springt zu ihm.
- Strg+Pfeil hoch / Strg+Pfeil runter springt zwischen Prompts. Einen Befehl oder seine Ausgabe
  kopierst du über das Kontextmenü, die Palette oder eine Taste.
- Befehlsverlauf (Strg+Umschalt+R): Enter fügt ein, Umschalt+Enter führt aus. Liegt nur im
  Arbeitsspeicher.
- Korrekturen für fehlgeschlagene Befehle: Nach `gti status` erscheint klein `git status` neben dem
  Cursor. Tab oder ein Klick fügt es ein, Esc oder Weitertippen blendet es aus; von selbst läuft nie
  etwas. Das passiert auf deinem PC mit eingebauten Regeln (angelehnt an
  [thefuck](https://github.com/nvbn/thefuck)) und ist abschaltbar.<br>
  <img src="docs/screenshots/de/command-fix.png" alt="Terminal von build-01: gti pull ist mit command not found fehlgeschlagen und hat einen roten Balken, neben dem Cursor des neuen Prompts bietet ein kleines Feld git pull mit dem Hinweis auf die Tab-Taste an" width="720">
- Eine Benachrichtigung, wenn ein langer Befehl (Standard 10 s) fertig wird, während sein Tab nicht
  sichtbar ist; ein Klick holt den Bereich in den Fokus.
- Einrichtung, global und pro Verbindung: Automatisch (Standard; Rift schickt nach dem Login für bash,
  zsh und fish ein kleines einzeiliges Skript in die Sitzung; auf dem Server wird nichts gespeichert,
  es schaltet auch das Ordner-Folgen ein), Aus oder Manuell (Zeilen zum Kopieren in `.bashrc`,
  `.zshrc`, `config.fish`). Shells, die die Markierungen schon senden (starship,
  VS-Code-Einrichtung), brauchen nichts. Lokale PowerShell-Tabs haben sie auch, mit eigenem Schalter;
  cmd wird nicht unterstützt.
  Automatisch gilt auch für die Shell eines anderen Benutzers, die du dort mit `sudo su -`,
  `sudo -i` oder `su - benutzer` öffnest.
  Bash vor 4.4 meldet nicht, wann ein Befehl beginnt; in einer solchen Shell gibt es deshalb keinen
  Befehlsverlauf, keine Korrekturen und keine Einrichtung nach einem Benutzerwechsel.

</details>

<details>
<summary><b>Dateien: SFTP, FTP und FTPS</b></summary>

- Dateibereich für SSH-Tabs (Strg+Umschalt+E): SFTP über denselben Login, neben dem Terminal.
- SFTP-Verbindungen als reine Datei-Tabs: der volle SSH-Login (Schlüssel, Agent, Jump-Hosts,
  Host-Key-Prüfung), kein Terminal. Schnellverbindung mit `sftp://`.
- FTPS (explizit und implizit) und unverschlüsseltes FTP als reine Datei-Tabs. Bei unverschlüsseltem
  FTP warnt Rift vorher (immer, einmal pro Start oder nie, dazu „für diese Verbindung nicht mehr
  fragen“). FTPS-Zertifikate lassen sich festpinnen (nachsichtiger oder strenger Modus).
- Durchsuchen, sortieren, umbenennen, löschen, neuer Ordner, Upload per Drag and Drop, Download,
  Übertragungswarteschlange mit Fortschritt und Abbrechen. Uploads gehen erst in eine
  `.rift-part`-Datei, ein fehlgeschlagener Upload zerstört also nie die alte Datei.
- Rechte-Dialog (oktal oder per Kästchen, setuid/setgid/sticky, bei Ordnern auch rekursiv) mit
  Besitzer und Gruppe (SFTP), dazu Spalten für Besitzer, Gruppe und Rechte. FTP nutzt `SITE CHMOD`.
  Eine rekursive Änderung folgt nie einem Link, der zwischendurch untergeschoben wurde.
- Werkzeugleiste mit den üblichen Aktionen; in einem schmalen Bereich wandern sie in ein
  Überlaufmenü.
- Eine entfernte Datei im eigenen Editor öffnen: Rift lädt sie beim Speichern wieder hoch und fragt
  vorher, wenn sich die Kopie auf dem Server geändert hat. Nur reine Textformate gehen an die
  Standard-App, alles andere öffnet sich im Editor (Notepad).
- Ordner folgen: der Bereich folgt dem aktuellen Ordner der Shell (OSC 7, Schalter in der
  Werkzeugleiste; Rift zeigt die Zeile für deine Shell oder richtet es mit der Shell-Integration auf
  Automatisch ein).

</details>

<details>
<summary><b>Remotedesktop (RDP)</b></summary>

- RDP-Verbindungen öffnen sich als Tabs, mit Rifts eigenem Client (IronRDP): TLS und NLA/CredSSP,
  Benutzer, Passwort und Domäne aus Identitäten oder eigenen Zugangsdaten, an den Tab angepasst (der
  entfernte Desktop folgt der Tabgröße) oder in fester Größe.
- Das Serverzertifikat wird wie ein SSH-Host-Key geprüft: bei einem unbekannten fragt Rift mit dem
  Fingerabdruck, ein geänderter blockiert.
- Tastatur (auch Windows-Taste und AltGr) und Maus gehen an den entfernten Desktop, solange er den
  Fokus hat; Strg+Alt+Pos1 gibt die Tastatur an Rift zurück, Strg+Alt+Entf ist eine Schaltfläche.
  Text-Zwischenablage in beide Richtungen.

</details>

<details>
<summary><b>Andocken und Fenster</b></summary>

- Jeder Inhalt in jedem Bereich: SSH- und lokale Terminals, RDP-Desktops, SFTP-/FTP-Dateibereiche,
  die Werkzeuge und die Einstellungen, jeweils in einem eigenen Bereich mit eigenem Titel. Jeder
  davon lässt sich in einem Split öffnen (Menü der Seitenleiste, Palette, das +-Dropdown).
- Einen Tab oder einen Bereich an seinem Kopf auf einen Bereich ziehen und an einer Seite (dort
  teilen) oder in der Mitte (daneben) ablegen. Einen Bereich auf der Tableiste ablegen ergibt einen
  eigenen Tab, auf einem anderen Tab kommt er dazu. Trennlinien zum Ändern der Größe ziehen
  (Doppelklick: 50/50), einen Bereich innerhalb seines Tabs maximieren (Strg+Umschalt+Z), Bereiche
  über die Palette tauschen. Sitzungen laufen beim Verschieben weiter.
- Abreißbare Fenster: einen Tab oder Bereich aus dem Fenster in ein eigenes Fenster ziehen oder auf
  ein anderes Rift-Fenster (auch über die Kontextmenüs und die Palette). Terminals und RDP wandern
  zwischen Fenstern; Dateibereiche, Werkzeuge und Einstellungen bleiben in ihrem Fenster.

</details>

<details>
<summary><b>Werkzeuge</b></summary>

- Werkzeuge-Tab: Port-Check (Listen und Bereiche, mit dem Hinweis, nur eigene Hosts zu scannen),
  TCP- und ICMP-Ping, DNS-Abfrage, Passwort-Generator und Passphrasen-Generator (EFF-Wortliste).
- Kopierte Passwörter werden nach einer festgelegten Zeit aus der Zwischenablage entfernt (Standard
  30 s, 0 = nie).

</details>

<details>
<summary><b>Schlüssel und Identitäten</b></summary>

- Eine Identität ist ein wiederverwendbarer Login: ein Benutzername plus Passwort, privater Schlüssel
  oder SSH-Agent. Verbindungen wählen eine aus oder nutzen eigenen Benutzernamen und eigene
  Anmeldemethode. Ein leerer Benutzername wird beim Verbinden abgefragt.
- Passwörter: in der Windows-Anmeldeinformationsverwaltung gespeichert oder bei jedem Verbinden
  abgefragt.
- Schlüssel: Datei importieren, Schlüssel einfügen (OpenSSH oder PEM), einen erzeugen oder auf eine
  Schlüsseldatei auf der Platte verweisen (gespeichert wird nur der Pfad). Passphrase optional
  gespeichert. Öffentlichen Schlüssel mit einem Klick kopieren.
- Schlüsselverwaltung wie PuTTYgen (Einstellungen > Identitäten): jeder Schlüssel in `~/.ssh`, in
  Identitäten und im Agent, mit Typ, Bits, SHA256-/MD5-Fingerabdruck und Randomart. Ed25519-, ECDSA-
  oder RSA-Schlüssel erzeugen, Passphrase oder Kommentar ändern, zum Agent hinzufügen, eine Identität
  anlegen.
- Umwandeln: PuTTY-`.ppk` (v2, v3) nach OpenSSH und zurück, PEM/PKCS#8 nach OpenSSH, öffentlicher
  Schlüssel als OpenSSH oder RFC 4716. Der PuTTY-Import wandelt `.ppk`-Schlüssel auf Wunsch um.
- Öffentlichen Schlüssel auf einen Server kopieren (wie `ssh-copy-id`) über einen offenen Tab, ohne
  Duplikate.
- SSH-Agent: Windows-OpenSSH-Agent oder Pageant, auf Wunsch auf einen öffentlichen Schlüssel
  beschränkt.
- Agent-Weiterleitung (`ssh -A`): pro Verbindung, standardmäßig aus, nur zum Ziel (nie zu
  Jump-Hosts). Root auf diesem Server kann deine Schlüssel benutzen, solange du verbunden bist; der
  Editor warnt davor. Profil- und ssh-config-Importe schalten sie nie ein.
- Optional „Entsperrte Schlüssel merken“: ein einmal entsperrter Schlüssel bleibt bis zum Beenden von
  Rift entschlüsselt im Arbeitsspeicher, spätere Verbindungen fragen also nicht mehr nach der
  Passphrase. Standardmäßig aus, wird nie auf die Platte geschrieben.

</details>

<details>
<summary><b>Makros</b></summary>

- Gespeicherte Befehle pro Verbindung, pro Ordner oder global, die in die Sitzung getippt werden:
  über die Tableiste, das Kontextmenü, die Palette, Strg+Umschalt+M oder ein eigenes Tastenkürzel.
- Platzhalter (`{host}`, `{user}`, `{input:...}`), auf Wunsch an mehrere Sitzungen gleichzeitig.
- „Vor dem Ausführen bestätigen“ pro Makro: zeigt den genauen Text, der getippt wird, mit sichtbar
  gemachtem Enter, Leerzeichen am Ende und versteckten Zeichen, dazu die Zielsitzungen, und wartet auf
  Ausführen. Makros mit Steuerzeichen fragen immer.

</details>

<details>
<summary><b>Server-Widgets</b></summary>

- CPU mit Verlauf, RAM und Swap, Last, Datenträger, Netzwerk, Laufzeit und Betriebssystem für den
  Server des aktiven Tabs, dazu eigene Befehls-Widgets, in der Seitenleiste oder einer Statusleiste.
- Gelesen über die offene SSH-Verbindung, auf dem Server muss nichts installiert werden. Nur
  Linux-Server.
- Jedes eingebaute Widget hat sein eigenes Aktualisierungsintervall (1 s bis 5 min); fällige Werte
  teilen sich einen Befehl pro Takt. Abgefragt wird nur der Server des aktiven Tabs und nur, solange
  Rift nicht minimiert ist.

</details>

<details>
<summary><b>Import und Teilen</b></summary>

- Import aus `~/.ssh/config` (mit Include, Host-Mustern, ProxyJump und LocalForward / RemoteForward /
  DynamicForward als Portweiterleitungen, wenn in der Vorschau angehakt) und aus PuTTY-Sitzungen, mit
  einer Vorschau, was importiert und was übersprungen wird und warum.
- Import direkt aus installiertem MobaXterm, WinSCP und XPipe (ohne Exportdatei): SSH-, SFTP-, RDP-,
  FTP- und FTPS-Sitzungen mit ihren Ordnern, Schlüsseldateien und Jump-Hosts (Gateways, Tunnel).
  Passwörter werden nie gelesen; Rift fragt beim ersten Verbinden. Die Menüeinträge erscheinen nur,
  wenn die Daten der App gefunden werden.
- Profilexport in eine Datei zum Teilen, auf Wunsch mit Passwort verschlüsselt (Argon2id +
  XChaCha20-Poly1305) und auf Wunsch mit gespeicherten Geheimnissen. Beim Import zeigt Rift, was von
  selbst laufen würde (Startbefehle, Portweiterleitungen, Jump-Hosts, Agent-Weiterleitung), und
  schaltet es ab, außer du erlaubst es.

</details>

<details>
<summary><b>Schnellverbindung, Links, Befehlspalette, Tastenkürzel</b></summary>

- Befehlspalette (Strg+Umschalt+P in jeder Vorlage): unscharfe Suche über Verbindungen, Makros, Tab-
  und Bereichsaktionen, Einstellungsseiten, Import/Export, Design und Sprache. Wer `user@host` tippt,
  bekommt das Verbinden angeboten.
- Schnellverbindung: `user@host:port` in das Feld über der Suche der Seitenleiste tippen
  (Strg+Umschalt+N) und Enter drücken. Gleiche Host-Key-Prüfung und Abfragen wie bei gespeicherten
  Verbindungen; der Tab bietet „Als Verbindung speichern“ an. Die letzten 10 Ziele werden gemerkt
  (ohne Geheimnisse).
- `ssh://`-Links: optional, standardmäßig aus (Einstellungen > Verbindungen). Ein Link verbindet nie
  von selbst, Rift fragt erst und bietet eine passende gespeicherte Verbindung an. Ein laufendes Rift
  nimmt den Link entgegen.
- Kürzel-Vorlagen: Windows Terminal (Standard), MobaXterm, Royal TS, PuTTY und tmux (Präfix Strg+B,
  Folgen wie `ctrl-b c`). Was jede Vorlage setzt und woher die Werte stammen:
  [docs/presets.md](docs/presets.md) (Englisch).
- Jedes Tastenkürzel lässt sich ändern oder entfernen; deine Änderungen liegen über der Vorlage.
  Konflikte werden angezeigt, geänderte Belegungen lassen sich einzeln zurücksetzen.
- Tastenkürzel (für Aktionen und Makros) werden getippt (`ctrl-alt-d`, auch `Strg+Alt+D`) oder über
  die Tastatur-Schaltfläche neben dem Feld aufgenommen: Tasten drücken, eine zweite Taste innerhalb
  einer Sekunde ergibt eine Folge. Strg+Alt-Kürzel, die auf deinem Layout ein Zeichen tippen (AltGr,
  z. B. ist `ctrl-alt-q` auf deutschen Tastaturen `@`), bekommen eine Warnung, denn im Terminal
  gewinnt das Zeichen.

<img src="docs/animations/keymap.gif" width="100%" alt="Einstellungen > Tastatur: die Kürzel-Vorlage wird von Windows Terminal auf MobaXterm und dann auf tmux umgestellt, die Belegungen darunter ändern sich (Animation auf Englisch)">

</details>

<details>
<summary><b>Aussehen, Profile und Einstellungen</b></summary>

- Hell, dunkel oder wie Windows. Akzentfarbe: Rift-Lila oder eine eigene.
- Fensterhintergrund: Mica, Acrylic, Einfarbig oder ein Bild deiner Wahl (PNG, JPEG, WebP) mit
  Reglern für Unschärfe und Abdunkeln. Rift legt eine Kopie des Bildes in seinem Konfigordner ab.
- Menüs und Popups im Stil von Windows 11 mit Tastaturbedienung und Kürzel-Hinweisen. Zahlen richten
  sich nach der UI-Sprache (`1,5` auf Deutsch, `1.5` auf Englisch).
- Profile: getrennte Sätze aus Ordnern, Identitäten und Verbindungen, zum Beispiel Arbeit und
  Zuhause. Umschalten in der Seitenleiste; anlegen, umbenennen, duplizieren und löschen unter
  Einstellungen > Profile.
- Einstellungsseiten: Darstellung, Terminal, Lokale Shells, Verbindungen, Widgets, Identitäten,
  Tastatur, Makros, Profile, Speicherort, Updates, Über. Ein Suchfeld findet jede Einstellung, und
  jede Seite lässt sich mit einem Klick zurücksetzen.
- Standardwerte für neue Verbindungen (Port, Benutzer, Keepalive), Zeitlimit beim Verbinden,
  Rückfrage beim Schließen mit offenen Sitzungen.
- Konfigordner: `%APPDATA%\Rift`, ein beliebiger Ordner deiner Wahl (Rift verschiebt die Dateien)
  oder portabler Modus.
- **Zehn Sprachen**: Englisch, Deutsch, Spanisch, Französisch, Portugiesisch (Brasilien), Russisch,
  Chinesisch (vereinfacht und traditionell), Japanisch und Koreanisch, nach der Anzeigesprache von
  Windows oder von Hand eingestellt. Alle außer Englisch und Deutsch sind KI-Übersetzungen, die noch
  kein Muttersprachler geprüft hat.

<img src="docs/animations/background.gif" width="100%" alt="Einstellungen: der Fensterhintergrund wird von Einfarbig auf Bild umgestellt, die Regler für Unschärfe und Abdunkeln werden bewegt, dann das Terminal auf dem neuen Hintergrund (Animation auf Englisch)">

</details>

<details>
<summary><b>Willkommensseite</b></summary>

- Beim ersten Start: das Werkzeug wählen, von dem du kommst (Windows Terminal / OpenSSH, MobaXterm,
  Royal TS, PuTTY, XPipe, tmux), und Rift stellt Tastenkürzel, Kopieren und Einfügen, Cursor und
  Glocke passend ein und bietet an, dessen Verbindungen zu importieren.
- Sprache, Design, Akzentfarbe, Schrift und Größe mit Live-Vorschau anpassen, vorhandene Schlüssel
  aus `%USERPROFILE%\.ssh` und dem laufenden SSH-Agent anhaken, um daraus Identitäten zu machen, den
  Konfigordner wählen.
- Fragt einmal nach der Shell-Integration (Automatisch ist vorausgewählt, mit einer Erklärung, was sie
  tut und dass sie ein kleines Skript in die Sitzung schickt).
- Alles ist vorausgewählt: Enter übernimmt, Esc überspringt. Unter Einstellungen > Über lässt sich
  die Seite wieder öffnen.

</details>

## Standard-Tastenkürzel

Vorlage Windows Terminal. Die Standardbelegung nimmt der Shell nie einfache Strg+Buchstabe-Tasten
weg. Alle Belegungen lassen sich unter Einstellungen > Tastatur ändern.

| Aktion | Tasten |
|---|---|
| Befehlspalette | Strg+Umschalt+P |
| Schnellverbindung | Strg+Umschalt+N |
| Neuer Tab / Tab duplizieren | Strg+Umschalt+T / Strg+Umschalt+D |
| Neuer Tab mit lokaler Shell | Strg+Umschalt+L |
| Bereich schließen | Strg+Umschalt+W |
| Nächster / vorheriger Tab | Strg+Tab / Strg+Umschalt+Tab |
| Zu Tab 1 bis 8 | Strg+Alt+1 bis 8 |
| Rechts / unten teilen | Alt+Umschalt++ / Alt+Umschalt+- |
| Fokus zwischen Bereichen wechseln | Alt+Pfeiltaste |
| Bereichsgröße ändern | Alt+Umschalt+Pfeiltaste |
| Bereich maximieren / wiederherstellen | Strg+Umschalt+Z |
| Dateibereich | Strg+Umschalt+E |
| Kopieren / Einfügen | Strg+Umschalt+C / Strg+Umschalt+V |
| Suchen | Strg+Umschalt+F |
| Makro ausführen | Strg+Umschalt+M |
| Vorheriger / nächster Befehl (Shell-Integration) | Strg+Pfeil hoch / Strg+Pfeil runter |
| Befehlsverlauf | Strg+Umschalt+R |
| Vergrößern / Verkleinern / Zurücksetzen | Strg++ / Strg+- / Strg+0 |
| Seite hoch / runter scrollen | Strg+Umschalt+Bild auf / Bild ab |
| Vollbild | F11 |
| Einstellungen | Strg+, |

In der Seitenleiste: Enter öffnet, Umschalt+Enter öffnet in einem Split, F2 bearbeitet, Entf löscht,
Alt+Pfeil hoch/runter verschiebt. In einem RDP-Tab gibt Strg+Alt+Pos1 die Tastatur an Rift zurück.

## Sicherheitsmodell

- **Geheimnisse landen nie auf der Platte oder in Logs.** Passwörter, Schlüssel-Passphrasen und
  importierte private Schlüssel liegen in der Windows-Anmeldeinformationsverwaltung (DPAPI, an deinen
  Windows-Benutzer gebunden). Die Konfigdateien enthalten keine Geheimnisse, eine geleakte
  Konfiguration verrät also nur Hostnamen. Konfigdateien werden atomar geschrieben.
- **Host-Keys werden streng geprüft**, gegen `%USERPROFILE%\.ssh\known_hosts` (gemeinsam mit OpenSSH,
  inklusive gehashter Einträge, `@revoked` und `[host]:port`). Bei unbekannten Hosts erscheint der
  Fingerabdruck und Rift fragt, bevor es vertraut. Ein geänderter Schlüssel (auch ein geänderter
  Schlüsseltyp) oder ein widerrufener Schlüssel blockiert die Verbindung noch vor der
  Authentifizierung, zeigt alten und neuen Fingerabdruck und schreibt nichts. Eine Option „alle
  akzeptieren“ gibt es nicht. RDP-Serverzertifikate werden genauso geprüft; FTPS-Zertifikate lassen
  sich festpinnen.
- **Optionale Sperre per Windows Hello.** Gespeicherte Passwörter und Schlüssel brauchen nach N
  Minuten Leerlauf, einer Windows-Sperre oder dem Energiesparmodus wieder Windows Hello (Gesicht,
  Fingerabdruck oder PIN). Standardmäßig aus. Das schützt vor jemandem an deinem entsperrten PC, nicht
  vor Schadsoftware, die unter deinem Konto läuft.
- **Schlüsseldateien auf Netzwerkpfaden werden standardmäßig abgelehnt.** Einen Schlüssel auf einer
  Freigabe oder einem Netzlaufwerk zu öffnen, könnte deine Windows-Anmeldedaten an diesen Server
  schicken; eine Einstellung erlaubt vertrauenswürdige Freigaben.
- **Entsperrte Schlüssel bleiben standardmäßig gesperrt.** „Entsperrte Schlüssel merken“ muss man
  selbst einschalten; ist es an, liegen entschlüsselte Schlüssel nur im Arbeitsspeicher, bis Rift
  beendet wird, und werden verworfen, sobald du es ausschaltest.
- **Ein Import startet nichts von selbst.** Geteilte Profile und Importe zeigen Startbefehle,
  Portweiterleitungen, Jump-Hosts und Agent-Weiterleitung und schalten sie ab, außer du erlaubst es;
  Agent-Weiterleitung wird durch einen Import nie eingeschaltet.
- **Eine kaputte Konfiguration wird nie stillschweigend überschrieben.** Eine von Hand bearbeitete
  oder abgeschnittene Datei wird in `*.bad-<Zeitstempel>` umbenannt und die App startet mit einem
  Fehlerbanner.
- **Signierte Updates.** Rift prüft GitHub Releases über HTTPS (abschaltbar). Jedes Release enthält
  den Installer und ein kleines Manifest `rift-release <version> <sha256 des Installers>`, signiert
  mit einem ed25519-Schlüssel (`ssh-keygen -Y sign`, Namespace `rift-release`). Der öffentliche
  Schlüssel ist ins Programm eingebaut. Rift prüft Signatur und Hash, verlangt eine echt neuere
  Version (kein Downgrade) und führt sonst nichts aus. Einen Download kannst du selbst mit
  `ssh-keygen -Y verify` prüfen; der öffentliche Schlüssel ist `RELEASE_PUBKEY` in `src/update.rs`.
  Mit „Updates automatisch installieren“ (standardmäßig an, wirkt nur bei aktiver Update-Prüfung)
  lädt Rift eine neue Version im Hintergrund nach `%LOCALAPPDATA%\Rift\updates` und prüft sie, ein
  Hinweis bietet „Jetzt neu starten“ an, sonst wird sie beim Schließen von Rift still installiert.
  Direkt vor dem Start sperrt Rift die Datei und prüft Signatur und Hash erneut, eine auf der Platte
  ausgetauschte Datei läuft also nie. Ist der Schalter aus, bietet ein Hinweis die Ein-Klick-
  Installation an. Nach „Jetzt neu starten“ oder „Installieren und neu starten“ startet Rift von
  selbst neu, nie mit Adminrechten.
- **Die Shell-Integration tippt nur ein festes Skript.** Im Modus Automatisch schickt Rift eine feste
  Zeile aus dem Programm (ohne eingesetzte Benutzerdaten oder Serverausgaben) nur in
  SSH-Terminalsitzungen (nie SFTP, FTP oder RDP), nur nachdem sich die Login-Shell als bash, zsh oder
  fish gemeldet hat, nie wenn ein Startbefehl gesetzt ist und nie, wenn die Shell schon
  OSC-133-Markierungen sendet. Was du in diesen ersten Momenten tippst, wartet im Arbeitsspeicher
  (höchstens 64 KiB, nie protokolliert) und folgt unverändert, sobald die Shell bereit ist; so kann es
  sich nicht mit dem Skript vermischen. Klappt die Einrichtung nicht, geht deine Eingabe nach wenigen
  Sekunden ohne sie raus; Strg+C überspringt das Warten. Fragt der Login nach einem Passwort oder
  etwas anderem, schickt Rift kein Skript. Ist nach einer gescheiterten Einrichtung kein Prompt zu
  sehen, geht nur die erste Zeile deiner Eingabe raus, ohne Enter, und Rift sagt es dir.
  Auch die Shell eines anderen Benutzers (`sudo su -`, `sudo -i`, `su - benutzer`) bekommt das
  Skript, aber nur an einer leeren Zeile, die nach einem Shell-Prompt aussieht, nie bei der Frage
  nach dem Passwort. Was du bis dahin tippst, auch das Passwort, geht direkt an den Server und wird
  weder zurückgehalten noch protokolliert. Diese Shell bekommt eine eigene Nonce, die mit dem
  Verlassen ungültig wird, und von solchen Befehlen kommen nur die von root in den Verlauf.
  Auf dem Server wird nichts gespeichert. Automatisch
  ist der Standard; abschalten kannst du das auf der Willkommensseite, in den Einstellungen und pro
  Verbindung. Befehlszeilen, die darüber sichtbar werden, liegen für den Befehlsverlauf im
  Arbeitsspeicher und werden nie protokolliert. Das Snippet trägt eine zufällige Nonce pro Sitzung;
  gemeldete Befehlszeilen und Verlaufseinträge brauchen sie, also können Serverausgaben oder eine
  verschachtelte Shell keine Befehle in den Verlauf schmuggeln.
  (Bash vor 4.4 bekommt deshalb keinen Verlauf.)
  Verlaufseinträge sind einzeilig, ohne
  Steuerzeichen oder unsichtbare Bidi-Zeichen, und werden per Bracketed Paste eingefügt.
  Windows-Benachrichtigungen lassen den Befehl weg, außer du schaltest das ein.
- Der Signaturschlüssel für Releases bleibt auf dem PC des Entwicklers, nie im Repo oder in der CI.

## Datenschutz

Rift sammelt nichts und hat keine Konten. Neben deinen eigenen Verbindungen greift Rift nur für die
Update-Prüfung gegen GitHub Releases aufs Netz zu, und die lässt sich in den Einstellungen abschalten.

## Performance

Release-Build unter Windows 11, Mediane:

| | |
|---|---|
| Kaltstart bis zum ersten Bild, 500 Verbindungen in 20 Ordnern | **~260 ms** (Rifts eigener Code: ~11 ms) |
| Schlüssel-Login bei 50 ms Latenz, bis die Shell bereit ist | **~435 ms** (OpenSSH für Windows: ~540 ms) |
| Passwort-Login bei 50 ms Latenz | **~370 ms** |
| Host, dessen IPv6-Adresse nicht antwortet | **~265 ms** statt 2 s Timeout |
| Echo-Rundlauf, Taste bis Bildschirmpuffer | **~66 µs**, Tasten warten nie auf das Terminal |
| Ausgabedurchsatz | **~100 MiB/s**, außerhalb des UI-Threads geparst, mit dem nächsten Bild gezeichnet |
| Leerlauf mit 5 offenen Sitzungen | **~0,5 %** eines CPU-Kerns, **~25 MB** privater Speicher |
| Installer | **9 MiB**, eine exe, keine Laufzeitumgebung nötig |

Wie: nichts Langsames auf dem Startpfad, der Tab öffnet sich mit demselben Klick wie das Verbinden,
Happy Eyeballs (RFC 8305) für IPv6/IPv4, Terminal- und Shell-Anfrage werden zusammen geschickt, RSA
ohne auf die Algorithmusliste des Servers zu warten, Schlüssel-Entschlüsselung außerhalb der
Netzwerk-Threads, und der Cursor blinkt nur im aktiven Fenster.

Alle Zahlen und wie man sie nachmisst: [docs/benchmarks.md](docs/benchmarks.md) (Englisch).

## Installation

`Rift-Setup-<version>.exe` von der Seite [Releases](https://github.com/MinecollYT/rift/releases)
herunterladen und ausführen. Der Installer installiert pro Benutzer nach
`%LOCALAPPDATA%\Programs\Rift`, ohne Adminrechte (der Ordner lässt sich ändern). Beim Deinstallieren
bleiben deine Einstellungen erhalten, außer du hakst das Entfernen der Einstellungen an.

Portabler Modus: eine Datei `rift.portable` neben `rift.exe` legt die Konfiguration neben die exe.

Der Installer hat noch keine Authenticode-Signatur, deshalb warnt SmartScreen beim ersten Download.
Prüfe stattdessen die Release-Signatur, wie unter [Sicherheitsmodell](#sicherheitsmodell)
beschrieben.

Voraussetzung: Windows 11 (x64).

## FAQ

<details>
<summary><b>Kann ich meine Sitzungen aus PuTTY, MobaXterm oder WinSCP übernehmen?</b></summary>

Ja: PuTTY, MobaXterm, WinSCP, XPipe und `~/.ssh/config` (über das Profilmenü der Seitenleiste oder
die Befehlspalette, „Aus ... importieren“). Die Willkommensseite bietet das für das Werkzeug an, von
dem du kommst, wenn sie dessen Sitzungen findet. Eine Vorschau zeigt, was importiert und was
übersprungen wird; Passwörter werden nicht übernommen.

</details>

<details>
<summary><b>Nutzt Rift meine vorhandene <code>known_hosts</code> und meine Schlüssel?</b></summary>

Ja. Host-Keys werden aus `%USERPROFILE%\.ssh\known_hosts` gelesen und dorthin geschrieben, dieselbe
Datei, die OpenSSH nutzt. Schlüsseldateien werden an Ort und Stelle benutzt (gespeichert wird nur der
Pfad), und der Windows-OpenSSH-Agent und Pageant funktionieren als Identitäten.

</details>

<details>
<summary><b>Wo liegt meine Konfiguration, und kann ich sie synchronisieren?</b></summary>

Standardmäßig in `%APPDATA%\Rift`, oder in einem beliebigen Ordner, den du unter Einstellungen >
Speicherort wählst, oder im portablen Modus neben der exe. Die Dateien enthalten keine Geheimnisse,
ein synchronisierter Ordner ist also in Ordnung; Geheimnisse bleiben in der
Anmeldeinformationsverwaltung des jeweiligen PCs.

</details>

<details>
<summary><b>Darf ich Rift bei der Arbeit nutzen?</b></summary>

Siehe [Lizenz](#lizenz). Rift ist nur für Privatpersonen. Für die Nutzung bei der Arbeit oder in
einem Unternehmen braucht es eine eigene schriftliche Vereinbarung mit dem Autor.

</details>

## Stand und bekannte Einschränkungen

Rift ist jung. Automatisch getestet sind: Umgang mit der Konfiguration, Host-Key-Logik, der
SSH-Client gegen einen Server im selben Prozess, SFTP und FTP/FTPS gegen lokale Testserver,
Terminal-Emulation und Befehlsblöcke, Importe, Teilen von Profilen und die Prüfung signierter
Updates. Optionale Integrationstests prüfen SSH, SFTP, FTP/FTPS, RDP, Schlüssel und Importe
gegen echte Server in Docker (OpenSSH, vsftpd, xrdp, puttygen) und die Shell-Integration in echten
bash-, zsh- und fish-Shells. Jede Ansicht wurde in drei Screenshot-Durchläufen geprüft (Englisch und Deutsch, hell und
dunkel).

Grenzen:

- Nur Windows 11 x64. Keine Authenticode-Signatur (SmartScreen-Warnung).
- Die meisten Funktionen vom 13.12.2026 (Palette, Schnellverbindung, Fenster, lokale Shells,
  Dateibereich, SFTP-Tabs, Schlüsselverwaltung, Werkzeuge, Protokollierung, Hervorhebung,
  Agent-Weiterleitung, Windows Hello, RDP, Andocken, Shell-Integration), die Sortierung per Drag
  and Drop in der Seitenleiste und Rückgängig beim Löschen (14.12.2026) haben automatische Tests
  für ihre Logik, wurden aber noch nicht von Hand gegen echte Server durchgeklickt.
- RDP: noch nicht von Hand gegen einen Windows-Host mit NLA getestet. Kein Ton, keine
  Laufwerksumleitung, kein RD Gateway und kein Kerberos; nur Text in der Zwischenablage. Gegen
  xrdp (ohne NLA) landet ein falsches Passwort im Anmeldebildschirm von xrdp, Rift kann es daher
  nicht als Anmeldefehler zeigen (mit Windows und NLA schon).
- Shell-Integration: die Markierung eines Befehls geht verloren, wenn beim Verkleinern des Fensters die
  markierte Zelle abgeschnitten wird. bash meldet die Befehlszeile nicht selbst, deshalb liest Rift sie
  vom Bildschirm; bei falscher Locale auf dem Server kann eine umbrochene Zeile abgeschnitten ankommen.
- Dateibereich: noch kein Upload oder Download ganzer Ordner.
- Splits und Tabs zum selben Server öffnen jeweils eine eigene SSH-Verbindung.
- Import aus Royal TS und mRemoteNG: noch nicht (die brauchen Exportdateien). Kein Cloud-Sync (mit
  Absicht).
- `cargo audit` meldet keine Sicherheitslücken. Es warnt nur bei indirekten Crates: nicht mehr
  gepflegt sind `atomic-polyfill`, `instant`, `paste`, `pin-utils`, `rustls-pemfile`, `ttf-parser`,
  `zbus_names`, `zvariant`, `zvariant_derive` (meist über GPUI), dazu Hinweise auf Unsoundness bei
  `heapless` 0.7 (über die Smartcard-Unterstützung von IronRDP).

## Aus dem Quellcode bauen

Du brauchst Windows 11, die stabile Rust-Toolchain (rustup nimmt sie aus `rust-toolchain.toml`) und
die MSVC Build Tools mit einem Windows SDK. Für die eigene private Nutzung selbst zu bauen ist in
Ordnung. Builds oder veränderte Versionen weiterzugeben ist nicht erlaubt (siehe [Lizenz](#lizenz)).

```
cargo build --release
cargo test
```

Testserver zum Ausprobieren:

- `cargo run --example echo_server` startet einen lokalen SSH-Testserver auf Port 2222 (Passwort
  `test`).
- `cargo run --example demo_server` ist der Server hinter den Screenshots: er lauscht auf 127.0.0.2
  bis 127.0.0.5 Port 22, nimmt jeden Benutzer mit Passwort `test` oder jedem Schlüssel an, beantwortet
  ein paar Befehle (`fastfetch`, `htop`, `df -h`, `git pull`, ...) mit Markierungen für die
  Shell-Integration, füttert die Server-Widgets und stellt per SFTP ein kleines falsches Webroot
  bereit.
- `scripts/audit-tour.ps1 -Out <Ordner> -Readme` baut die README-Screenshots mit einem Demo-Profil in
  einer isolierten portablen Konfiguration neu (nur für Entwickler, Feature `audit-tour`, nie in
  Release-Builds). Mit `-Lang de` entstehen die deutschen Bilder für `docs/screenshots/de/`. Ohne
  `-Readme` nimmt es jede Ansicht für eine Sichtprüfung auf.
- `scripts/docker-tests.ps1` führt die Integrationstests gegen echte Server in Docker aus (OpenSSH,
  vsftpd, xrdp, puttygen; optional, braucht Docker, etwa 1 Minute; räumt die Container danach weg).

## Danksagung

Gebaut auf [GPUI](https://www.gpui.rs/), [gpui-component](https://github.com/longbridge/gpui-kit),
[russh](https://github.com/warp-tech/russh), [alacritty_terminal](https://github.com/alacritty/alacritty),
[IronRDP](https://github.com/Devolutions/IronRDP) und vielen weiteren Open-Source-Crates. Lizenzen und
Quellen: [THIRD_PARTY.md](THIRD_PARTY.md); der Installer legt jeden Lizenztext als
`THIRD_PARTY_LICENSES.txt` bei; Einstellungen > Über öffnet die Lizenzdateien. Rift übernimmt keinen
Code aus GPL- oder AGPL-Projekten. Das Aussehen ist von [Arke](https://github.com/Koimsurai/Arke)
inspiriert und von Grund auf neu gebaut.

## Lizenz

[PolyForm Strict 1.0.0](LICENSE): nur für die private Nutzung. Du darfst den Code oder das Programm
weder ändern noch weitergeben. Alle anderen Rechte vorbehalten. Eine kommerzielle Nutzung ist nur mit
einer eigenen schriftlichen Vereinbarung möglich; Kontakt zum Autor über
[GitHub](https://github.com/MinecollYT).

## KI-Hinweis

Rift ist mit Claude gebaut, aber von einem ganz normalen Menschen getestet :)
