<p align="center"><img src="docs/icons/final/rift.svg" width="96" alt="Logotipo de Rift"></p>

<h1 align="center">Rift</h1>

<p align="center"><b>Un administrador de conexiones nativo para Windows 11: SSH, SFTP, FTP/FTPS, RDP y shells locales.</b><br>
Renderizado por GPU, escrito en Rust. Un único exe pequeño, sin Electron, sin nube.</p>

<p align="center">
  <a href="https://github.com/MinecollYT/rift/releases"><img src="https://img.shields.io/github/v/release/MinecollYT/rift?label=release&color=7c3aed" alt="Última versión"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-7c3aed" alt="Windows 11 x64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-PolyForm%20Strict%201.0.0-7c3aed" alt="Licencia: PolyForm Strict 1.0.0"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.de.md">Deutsch</a> · <b>Español</b> · <a href="README.fr.md">Français</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.ru.md">Русский</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/hero-light.png">
  <img src="docs/screenshots/hero.png" alt="Ventana principal de Rift: carpetas de conexiones en la barra lateral con widgets de servidor debajo, tres pestañas, la activa dividida en un terminal SSH que muestra fastfetch y el panel de archivos SFTP del mismo servidor">
</picture>

<div align="center">

### Descarga

**[Rift-Setup.exe de la última versión](https://github.com/MinecollYT/rift/releases/latest)** · Windows 11 x64 · se instala por usuario, sin derechos de administrador

</div>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>~260 ms</h3>del arranque en frío al primer fotograma<br><sub>con 500 conexiones en 20 carpetas</sub></td>
    <td align="center" width="25%"><h3>~435 ms</h3>inicio de sesión con clave con 50 ms de latencia<br><sub>OpenSSH para Windows: ~540 ms</sub></td>
    <td align="center" width="25%"><h3>0</h3>secretos en archivos de configuración<br><sub>solo el Administrador de credenciales de Windows</sub></td>
    <td align="center" width="25%"><h3>0</h3>telemetría, cuentas<br>o nube<br><sub>solo una búsqueda de actualizaciones, que se puede desactivar</sub></td>
  </tr>
</table>

## Por qué Rift

- **Una ventana para cada forma de entrar en un equipo.** Terminales SSH, paneles de archivos SFTP y FTP,
  escritorios RDP, shells locales y pequeñas herramientas de red, lado a lado en pestañas y divisiones.
- **Es rápido, y se puede medir.** Unos 260 ms hasta el primer fotograma con 500 conexiones y un inicio
  de sesión con clave unos 100 ms más rápido que OpenSSH con 50 ms de latencia. Consulta [Rendimiento](#rendimiento).
- **Guarda los secretos donde Windows los guarda.** Las contraseñas, las frases de contraseña y las claves
  importadas están en el Administrador de credenciales de Windows. La configuración contiene nombres de host, no credenciales.
- **Es estricto con las claves de host.** Las claves desconocidas se muestran antes de que confíes en ellas y las
  claves modificadas bloquean la conexión. No hay ningún interruptor para desactivarlo.
- **Encaja con las herramientas que ya conoces.** Importa desde `~/.ssh/config`, PuTTY, MobaXterm, WinSCP y
  XPipe, y empieza con un ajuste preestablecido de atajos de Terminal de Windows, MobaXterm, Royal TS, PuTTY o tmux.

## Funciones

<table>
  <tr>
    <td width="50%" valign="top"><a href="docs/animations/connect-hostkey.gif"><img src="docs/screenshots/connect.png" alt="Abriendo web-01: el cuadro de diálogo de clave de host desconocida muestra la huella digital SHA256 de 127.0.0.2:22 con Cancelar y Confiar y conectar"></a><br><b>Conectar</b><br>La pestaña se abre con el mismo clic; una clave de host desconocida muestra primero su huella digital. <a href="docs/animations/connect-hostkey.gif">Ver la animación</a>.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/connection-editor.png" alt="Editor de conexión de web-02: protocolo SSH con una breve indicación, host, puerto, identidad guardada, carpeta, etiqueta de color e icono, host de salto bastion y un reenvío de puertos local de 8080 a 127.0.0.1:80"><br><b>Editor de conexión</b><br>SSH, SFTP, FTP, FTPS y RDP, con hosts de salto y reenvíos de puertos.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-gutter.png" alt="Terminal con una barra de color a la izquierda de cada comando: verde para ls, git pull, uptime y df, rojo para cat /etc/shadow, que falló con Permission denied"><br><b>Bloques de comandos</b><br>Barra verde si tiene éxito, roja si el comando falla; código de salida y duración al pasar el puntero.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-sticky.png" alt="Desplazado por la larga salida de journalctl, la línea de comandos permanece fija arriba con Exit 0 a la derecha"><br><b>Encabezado de comando fijo</b><br>El comando permanece arriba mientras te desplazas por su salida.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-history.png" alt="Selector del historial de comandos sobre el terminal, con journalctl -u nginx -n 80, df -h, uptime, cat /etc/shadow, git pull y ls -la, y la indicación Entrar: insertar en el prompt, Mayús+Entrar: ejecutar"><br><b>Historial de comandos</b><br>Ctrl+Mayús+R lista los comandos anteriores; Entrar inserta, Mayús+Entrar ejecuta.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/file-permissions-light.png" alt="Tema claro: pestaña SFTP de la conexión shop files en /var/www/shop con columnas de tamaño, modificado, permisos, propietario y grupo, y el cuadro de diálogo de permisos de deploy.sh con octal 750, casillas de lectura, escritura y ejecución y listas desplegables de propietario y grupo"><br><b>Panel de archivos</b><br>SFTP, FTP y FTPS junto al terminal o en su propia pestaña.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/rdp.png" alt="Pestaña RDP de office-pc que pide nombre de usuario y contraseña, con Cancelar y Conectar"><br><b>Escritorio remoto</b><br>Cliente RDP propio de Rift; el certificado del servidor se comprueba como una clave de host.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/docking.png" alt="El panel de terminal de web-01 arrastrado sobre el panel de archivos; la mitad derecha del panel de destino aparece resaltada como zona de colocación"><br><b>Acoplamiento</b><br>Suelta pestañas y paneles en cualquier lado de un panel, o en su propia ventana.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/key-manager.png" alt="Configuración > Identidades: la identidad deploy key y la lista de claves SSH con una clave expandida: tipo, comentario, huellas digitales SHA256 y MD5, archivo, randomart y botones para copiar, guardar como RFC 4716 o PuTTY, cambiar la frase de contraseña o el comentario, agregar al agente y copiar al servidor"><br><b>Administrador de claves</b><br>Cada clave con huellas digitales y randomart; generar, convertir, copiar a un servidor.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/macro-confirm.png" alt="Cuadro de diálogo de confirmación ¿Ejecutar Restart nginx? escrito en web-01 y web-02, con las dos líneas y un símbolo de Entrar al final de cada una, Cancelar y Ejecutar"><br><b>Macros</b><br>Comandos guardados para una o varias sesiones, mostrados exactamente antes de ejecutarse.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/settings-widgets.png" alt="Configuración > Widgets: CPU 2 s, RAM 10 s, Discos 1 min, Carga 10 s, Red 2 s, Tiempo activo 1 min y Sistema 5 min, cada uno con una ubicación (barra lateral o barra de estado), un interruptor y flechas para reordenar"><br><b>Widgets de servidor</b><br>CPU, RAM, discos, red y más, leídos a través de la conexión SSH abierta.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/import-preview.png" alt="Vista previa de la importación desde MobaXterm: cuatro sesiones (SSH, RDP, FTP y una en Work / Lab) se importarán, una sesión VNC se omite porque Rift no tiene VNC; las contraseñas guardadas no se importan"><br><b>Importar</b><br>Desde ssh config, PuTTY, MobaXterm, WinSCP y XPipe, con vista previa.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/command-palette.png" alt="Paleta de comandos sobre la ventana principal con las entradas Conectar de todas las conexiones guardadas con sus hosts y las entradas Conectar en división a la derecha"><br><b>Paleta de comandos</b><br>Búsqueda aproximada entre conexiones, macros, acciones de pestañas y ajustes.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/welcome.png" alt="Página de bienvenida, vista Personalizar: qué usabas antes (Terminal de Windows), importar conexiones de ~/.ssh/config, idioma, tema, color de énfasis, fuente del terminal y tamaño de fuente con vista previa en directo"><br><b>Página de bienvenida</b><br>Elige la herramienta de la que vienes y Rift adopta sus atajos y su forma de copiar y pegar.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-port-check.png" alt="Pestaña Herramientas, comprobación de puertos de 127.0.0.2 para 22, 80, 443, 3306, 5432 y 8080: 22 abierto (ssh), los demás cerrados"><br><b>Comprobación de puertos</b><br>Listas y rangos, abierto, cerrado y filtrado, con nombres de servicio.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-passphrase.png" alt="Generador de contraseñas en modo frase de contraseña: seis palabras con inicial mayúscula y un dígito, unos 68 bits de entropía"><br><b>Generador de contraseñas y frases de contraseña</b><br>El portapapeles se borra de nuevo a los 30 s (configurable).</td>
  </tr>
</table>

- **Conexiones**: SSH, SFTP, FTP, FTPS y RDP en carpetas con etiquetas de color e iconos, ordenadas por nombre
  o arrastrando y soltando, hosts de salto encadenados, reenvíos de puertos locales, remotos y SOCKS5.
- **Terminal**: pestañas y divisiones, truecolor, búsqueda en el historial, reglas de resaltado, registros de sesión y
  shells locales (PowerShell, cmd, WSL).
- **Integración del shell**: bloques de comandos mediante OSC 133, saltos entre prompts, un aviso cuando termina un comando
  largo.
- **Archivos**: paneles SFTP, FTP y FTPS con cola de transferencias, cargas seguras, permisos, edición en tu
  propio editor, seguimiento de la carpeta del shell.
- **Escritorio remoto**: RDP con TLS y NLA, ajuste a la pestaña, teclado completo, portapapeles de texto en ambos sentidos.
- **Acoplamiento y ventanas**: cualquier contenido en cualquier panel, arrastrar para dividir o unir, ventanas desprendibles.
- **Herramientas**: comprobación de puertos, ping TCP e ICMP, consulta DNS, generador de contraseñas y frases de contraseña.
- **Claves e identidades**: inicios de sesión reutilizables, un administrador de claves al estilo de PuTTYgen, conversión de `.ppk`,
  `ssh-copy-id`, agente OpenSSH de Windows o Pageant, reenvío del agente opcional.
- **Macros**: por conexión, carpeta o globales, con marcadores y un paso de confirmación opcional.
- **Widgets de servidor**: estadísticas de servidores Linux en la barra lateral o la barra de estado, sin instalar nada en el
  servidor.
- **Importación y uso compartido**: desde ssh config, PuTTY, MobaXterm, WinSCP y XPipe; exportación de perfiles,
  con cifrado opcional.
- **Conexión rápida y atajos**: `user@host` desde un campo o la paleta, vínculos `ssh://` opcionales, cinco
  ajustes preestablecidos de atajos, todas las teclas reasignables.
- **Aspecto y configuración**: claro, oscuro, color de énfasis, Mica, Acrílico o una imagen de fondo, perfiles,
  modo portátil, diez idiomas de la interfaz.

[Todas las funciones en detalle](#todas-las-funciones) · [Atajos de teclado predeterminados](#atajos-de-teclado-predeterminados) · [Modelo de seguridad](#modelo-de-seguridad)

## Todas las funciones

Haz clic en un área para expandirla.

<details>
<summary><b>Conexiones y protocolos</b></summary>

- Tipos de conexión: **SSH** (terminal), **SFTP** (solo panel de archivos), **FTP**, **FTPS** (explícito e
  implícito) y **RDP**. Los shells locales se abren desde el menú + (consulta Terminal).
- Barra lateral con carpetas y subcarpetas, etiquetas de color (9 colores) y un cuadro de búsqueda que filtra mientras
  escribes y conserva la ruta de carpeta de cada coincidencia.
- Ordena por nombre o en tu propio orden: arrastra conexiones y carpetas por encima, por debajo o dentro de una carpeta
  (Alt+Flecha arriba/abajo, "Mover a la carpeta..." en el menú contextual), con Deshacer en el aviso. El orden
  se incluye al exportar el perfil.
- Al eliminar una conexión o una carpeta aparece un aviso con Deshacer: la entrada vuelve al mismo lugar
  con todos sus ajustes, una carpeta recupera su contenido, las contraseñas y frases de contraseña guardadas se conservan
  hasta que el aviso desaparece.
- Iconos para conexiones y carpetas: unos 240 para elegir (símbolos de Lucide más logotipos de sistemas operativos y servicios
  como Debian, Proxmox, Docker o PostgreSQL), con búsqueda en inglés y en el idioma de la interfaz, teñidos con la
  etiqueta de color. La barra lateral y las pestañas los muestran.
- Doble clic o Entrar abre una conexión en una pestaña nueva, Mayús+Entrar la abre en una división junto al
  panel actual. "Abrir todas" en una carpeta abre cada conexión que contiene como pestañas.
- Menú contextual: abrir, abrir en división a la derecha o abajo, editar (F2), duplicar, eliminar (Supr), nueva
  conexión, nueva carpeta, editar carpeta (nombre e icono), cambiar icono. Al eliminar una carpeta, su
  contenido sube un nivel y no se pierde ninguna conexión.
- Campos de la conexión: nombre, host, puerto, credenciales, carpeta, etiqueta de color, icono, nota, comando de inicio
  (se ejecuta tras iniciar sesión), intervalo de keepalive, host de salto, reenvíos de puertos, reenvío del agente y modo de
  integración del shell. El editor muestra una breve indicación por protocolo y solo los campos que ese protocolo usa.
- Hosts de salto (ProxyJump), también encadenados. Cada salto comprueba su propia clave de host e inicia sesión con su propia
  identidad. Un host de salto eliminado o dañado muestra un icono de advertencia con el motivo.
- Reenvío de puertos por conexión: local (`-L`), remoto (`-R`) y SOCKS5 dinámico (`-D`).
- La pestaña se abre con el mismo clic y muestra "Conectando con ..." hasta que el shell está listo. Una sesión fallida
  o interrumpida muestra el motivo con Volver a conectar, Cerrar y Editar conexión.
- Puntos de accesibilidad opcionales en la barra lateral (Configuración > Conexiones > Herramientas).

</details>

<details>
<summary><b>Terminal</b></summary>

- Pestañas y paneles divididos con cualquier disposición (dividir a la derecha, dividir hacia abajo), mueve el foco y cambia el tamaño de los paneles con el
  teclado, duplica una pestaña, ve a las pestañas 1 a 8.
- 256 colores y truecolor, texto ancho y no ASCII (diéresis, CJK, emoji), programas de pantalla completa como
  vim y htop, historial, zoom por panel, pantalla completa (F11).
- Búsqueda en la salida y en el historial (Ctrl+Mayús+F): distinguir mayúsculas, expresiones regulares, un contador de coincidencias, todas
  las coincidencias resaltadas.
- Copiar y pegar al estilo de Terminal de Windows (seleccionar, Ctrl+Mayús+C / V, Ctrl+C sin selección es
  SIGINT, menú contextual) o al estilo de PuTTY (seleccionar copia, el clic derecho pega).
- Familia de fuente, tamaño y alto de línea, estilo del cursor (barra, bloque, subrayado) y parpadeo, longitud del
  historial, campana (desactivada, destello, sonido).
- Reglas de resaltado: palabras o expresiones regulares en un color a tu elección (ajustes preestablecidos de error, advertencia y correcto). Solo afecta a la visualización; copiar y buscar ven el texto sin formato.
- Registros de sesión como en PuTTY: por conexión o para todas las sesiones, inicio y detención desde el menú contextual
  de la pestaña, texto sin formato (sin colores) o sin procesar. Las propias solicitudes de inicio de sesión de Rift nunca llegan al
  registro, pero la entrada que el servidor repite sí. Una pestaña que registra muestra un punto rojo parpadeante (estático con las animaciones de Windows
  desactivadas; también en el encabezado del panel en una división), y su información sobre herramientas indica el archivo.
- Pestañas de shell local: PowerShell 7, Windows PowerShell, cmd, todas las distribuciones de WSL y tus propios perfiles
  (programa, argumentos, carpeta de inicio, entorno). Ctrl+Mayús+L abre el predeterminado; las divisiones,
  la búsqueda, el resaltado y copiar y pegar funcionan como en las pestañas SSH.

</details>

<details>
<summary><b>Integración del shell</b></summary>

La integración del shell usa OSC 133, las mismas marcas que usan VS Code, Terminal de Windows e iTerm2, y convierte
la salida en bloques de comandos:

- Una barra de color a la izquierda de cada comando (verde correcto, rojo error), código de salida y duración al pasar el puntero, un clic
  en la barra selecciona la salida.
- El comando permanece fijo arriba mientras te desplazas por su larga salida; un clic salta hasta él.
- Ctrl+Flecha arriba / Ctrl+Flecha abajo salta entre prompts. Copia un comando o su salida desde el menú contextual,
  la paleta o una tecla.
- Selector del historial de comandos (Ctrl+Mayús+R): Entrar inserta, Mayús+Entrar ejecuta. Solo se guarda en memoria.
- Correcciones para comandos fallidos: tras `gti status` aparece un pequeño `git status` junto al cursor.
  Tab o un clic lo inserta, Esc o seguir escribiendo lo oculta; nunca se ejecuta por sí solo. Se calcula en tu
  equipo a partir de reglas integradas (inspirado en [thefuck](https://github.com/nvbn/thefuck)) y se puede desactivar.<br>
  <img src="docs/screenshots/command-fix.png" alt="Terminal de build-01: gti pull falló con command not found y tiene una barra roja; junto al cursor del nuevo prompt, un pequeño cuadro ofrece git pull con la indicación de la tecla Tab" width="720">
- Un aviso cuando termina un comando largo (10 s de forma predeterminada) mientras su pestaña no está a la vista; un clic
  enfoca el panel.
- Configuración, global y por conexión: Automática (predeterminada; Rift envía un pequeño script de una línea a la
  sesión tras iniciar sesión para bash, zsh y fish; no se escribe nada en el servidor, y además activa el
  seguimiento de carpeta), Desactivada o Manual (líneas para copiar en `.bashrc`, `.zshrc`, `config.fish`). Los shells que
  ya envían las marcas (starship, configuración de VS Code) no necesitan nada. Las pestañas locales de PowerShell también la tienen,
  con un interruptor propio; cmd no se admite.
  Automática también cubre el shell de otro usuario que abras allí con `sudo su -`, `sudo -i` o
  `su - usuario`.
  Bash anterior a 4.4 no informa de cuándo empieza un comando, así que en un shell así no hay
  historial de comandos, ni correcciones, ni configuración tras un cambio de usuario.

</details>

<details>
<summary><b>Archivos: SFTP, FTP y FTPS</b></summary>

- Panel de archivos para pestañas SSH (Ctrl+Mayús+E): SFTP con el mismo inicio de sesión, junto al terminal.
- Conexiones SFTP como pestañas solo de archivos: el inicio de sesión SSH completo (claves, agente, hosts de salto, comprobación de la clave de host),
  sin terminal. Conexión rápida con `sftp://`.
- FTPS (explícito e implícito) y FTP simple como pestañas solo de archivos. El FTP simple advierte primero (siempre, una vez
  por inicio o nunca, además de "No volver a preguntar para esta conexión"). Los certificados FTPS se pueden fijar
  (modo flexible o estricto).
- Explorar, ordenar, cambiar nombre, eliminar, nueva carpeta, cargar arrastrando y soltando, descargar, cola de transferencias con
  progreso y cancelación. Las cargas van primero a un archivo `.rift-part`, de modo que una carga fallida nunca destruye
  el archivo anterior.
- Cuadro de diálogo de permisos (octal o casillas, setuid/setgid/sticky, también recursivo para carpetas) con
  propietario y grupo (SFTP), además de columnas de propietario, grupo y permisos. FTP usa `SITE CHMOD`. Un
  cambio recursivo nunca sigue un vínculo que se haya intercambiado mientras tanto.
- Barra de herramientas con las acciones habituales; en un panel estrecho pasan a un menú de desbordamiento.
- Abre un archivo remoto en tu editor: Rift lo vuelve a cargar al guardar y pregunta antes si la copia del servidor
  cambió. Solo los tipos de texto sin formato van a la aplicación predeterminada; todo lo demás se abre en el Bloc de notas.
- Seguir la carpeta: el panel sigue la carpeta actual del shell (OSC 7, interruptor en la barra de herramientas; Rift
  muestra la línea que hay que agregar a tu shell o la configura con la integración del shell en Automática).

</details>

<details>
<summary><b>Escritorio remoto (RDP)</b></summary>

- Las conexiones RDP se abren como pestañas, con el cliente propio de Rift (IronRDP): TLS y NLA/CredSSP, usuario, contraseña
  y dominio de identidades o credenciales propias, ajuste a la pestaña (el escritorio remoto sigue el tamaño
  de la pestaña) o un tamaño fijo.
- El certificado del servidor se comprueba como una clave de host SSH: si es desconocido, pregunta con su huella digital; si
  ha cambiado, bloquea.
- El teclado (incluidas la tecla Windows y AltGr) y el ratón van al escritorio remoto mientras este tiene el foco;
  Ctrl+Alt+Inicio devuelve el teclado a Rift, Ctrl+Alt+Supr es un botón. Portapapeles de texto en ambos sentidos.

</details>

<details>
<summary><b>Acoplamiento y ventanas</b></summary>

- Cualquier contenido en cualquier panel: terminales SSH y locales, escritorios RDP, paneles de archivos SFTP/FTP, las herramientas
  y la configuración, cada uno en su propio panel con su propio título. Abre cualquiera de ellos en una división (menú de la barra lateral,
  paleta, el menú desplegable +).
- Arrastra una pestaña, o un panel por su encabezado, sobre un panel y suéltalo en un lado (se divide allí) o en el centro
  (junto a él). Suelta un panel en la barra de pestañas para que tenga su propia pestaña, o en otra pestaña para unirlo. Arrastra los divisores
  para cambiar el tamaño (doble clic: 50/50), maximiza un panel dentro de su pestaña (Ctrl+Mayús+Z), intercambia paneles desde
  la paleta. Las sesiones siguen en ejecución mientras se mueven.
- Ventanas desprendibles: arrastra una pestaña o un panel fuera de la ventana a su propia ventana, o sobre otra ventana de
  Rift (también en los menús contextuales y la paleta). Los terminales y RDP se mueven entre ventanas;
  los paneles de archivos, las herramientas y la configuración permanecen en su ventana.

</details>

<details>
<summary><b>Herramientas</b></summary>

- Pestaña Herramientas: comprobación de puertos (listas y rangos, con un aviso de analizar solo tus propios hosts), ping TCP e ICMP,
  consulta DNS, generador de contraseñas y generador de frases de contraseña (lista de palabras de la EFF).
- Las contraseñas copiadas se quitan del portapapeles tras un tiempo definido (30 s de forma predeterminada, 0 = nunca).

</details>

<details>
<summary><b>Claves e identidades</b></summary>

- Una identidad es un inicio de sesión reutilizable: un nombre de usuario más una contraseña, una clave privada o el agente SSH. Las conexiones
  eligen una, o usan su propio nombre de usuario y método de inicio de sesión. Un nombre de usuario vacío se pide al conectar.
- Contraseñas: guardadas en el Administrador de credenciales de Windows o solicitadas en cada conexión.
- Claves: importa un archivo, pega una clave (OpenSSH o PEM), genera una o apunta a un archivo de clave en el disco
  (solo se guarda la ruta). Frase de contraseña guardada opcional. Copia la clave pública con un clic.
- Administrador de claves como PuTTYgen (Configuración > Identidades): cada clave de `~/.ssh`, de las identidades y del
  agente, con tipo, bits, huellas digitales SHA256/MD5 y randomart. Genera claves Ed25519, ECDSA o RSA,
  cambia la frase de contraseña o el comentario, agrega al agente, crea una identidad.
- Convertir: `.ppk` de PuTTY (v2, v3) a OpenSSH y viceversa, PEM/PKCS#8 a OpenSSH, clave pública como OpenSSH
  o RFC 4716. La importación de PuTTY convierte las claves `.ppk` a petición.
- Copia una clave pública a un servidor (como `ssh-copy-id`) a través de una pestaña abierta, sin duplicados.
- Agente SSH: agente OpenSSH de Windows o Pageant, limitado opcionalmente a una clave pública.
- Reenvío del agente (`ssh -A`): por conexión, desactivado de forma predeterminada, solo hacia el destino (nunca hacia los hosts de
  salto). Root en ese servidor puede usar tus claves mientras estés conectado; el editor lo advierte. Las importaciones de perfiles
  y de ssh config nunca lo activan.
- "Recordar claves desbloqueadas" opcional: una clave desbloqueada una vez permanece descifrada en memoria hasta que se cierra Rift,
  de modo que las conexiones posteriores omiten la solicitud de la frase de contraseña. Desactivado de forma predeterminada, nunca se escribe en disco.

</details>

<details>
<summary><b>Macros</b></summary>

- Comandos guardados por conexión, por carpeta o globales, que se escriben en la sesión desde la barra de pestañas, el
  menú contextual, la paleta, Ctrl+Mayús+M o su propio atajo.
- Marcadores (`{host}`, `{user}`, `{input:...}`), que opcionalmente se envían a varias sesiones a la vez.
- "Preguntar antes de ejecutar" por macro: muestra el texto exacto que se escribirá, con Entrar, espacios finales
  y caracteres ocultos hechos visibles, y las sesiones de destino, y espera a que pulses Ejecutar. Las macros con
  caracteres de control siempre preguntan.

</details>

<details>
<summary><b>Widgets de servidor</b></summary>

- CPU con historial, RAM y swap, carga, discos, red, tiempo activo y sistema operativo del servidor de la pestaña activa,
  además de tus propios widgets de comandos, en la barra lateral o en una barra de estado.
- Se leen a través de la conexión SSH abierta, sin instalar nada en el servidor. Solo servidores Linux.
- Cada widget integrado tiene su propio intervalo de actualización (de 1 s a 5 min); los valores que toca actualizar comparten un comando por
  ciclo. Solo se consulta el servidor de la pestaña activa, y solo mientras Rift no esté minimizado.

</details>

<details>
<summary><b>Importación y uso compartido</b></summary>

- Importa desde `~/.ssh/config` (con Include, patrones Host, ProxyJump y LocalForward /
  RemoteForward / DynamicForward como reenvíos de puertos cuando se marcan en la vista previa) y desde las sesiones de
  PuTTY, con una vista previa de lo que se importa y lo que se omite y por qué.
- Importa directamente desde MobaXterm, WinSCP y XPipe instalados (sin archivo de exportación): sesiones SSH, SFTP, RDP, FTP
  y FTPS con sus carpetas, archivos de clave y hosts de salto (puertas de enlace, túneles). Las contraseñas
  nunca se leen; Rift las pide en la primera conexión. Las entradas de menú solo aparecen cuando se encuentran
  los datos de la aplicación.
- Exportación de perfiles a un archivo para compartirlo, con cifrado opcional mediante contraseña (Argon2id +
  XChaCha20-Poly1305) y opcionalmente con los secretos guardados. Al importar se muestra lo que se ejecutaría por sí solo
  (comandos de inicio, reenvíos de puertos, hosts de salto, reenvío del agente) y se desactiva a menos que lo
  permitas.

</details>

<details>
<summary><b>Conexión rápida, vínculos, paleta de comandos, atajos</b></summary>

- Paleta de comandos (Ctrl+Mayús+P en todos los ajustes preestablecidos): búsqueda aproximada entre conexiones, macros, acciones de pestañas y paneles,
  páginas de configuración, importación/exportación, tema e idioma. Al escribir `user@host` se ofrece conectar.
- Conexión rápida: escribe `user@host:port` en el campo situado sobre la búsqueda de la barra lateral (Ctrl+Mayús+N) y
  pulsa Entrar. La misma comprobación de la clave de host y las mismas solicitudes que en las conexiones guardadas; la pestaña ofrece "Guardar como
  conexión". Se conservan los últimos 10 destinos (sin secretos).
- Vínculos `ssh://`: opcionales, desactivados de forma predeterminada (Configuración > Conexiones). Un vínculo nunca conecta por sí
  solo, primero pregunta y ofrece una conexión guardada que coincida. Un Rift en ejecución recibe el vínculo.
- Ajustes preestablecidos de atajos: Terminal de Windows (predeterminado), MobaXterm, Royal TS, PuTTY y tmux (prefijo Ctrl+B,
  secuencias como `ctrl-b c`). Qué establece cada ajuste y de dónde salen los valores:
  [docs/presets.md](docs/presets.md).
- Cada atajo se puede cambiar o quitar; tus cambios se mantienen encima del ajuste preestablecido. Se muestran los conflictos
  y las asignaciones modificadas se pueden restablecer una por una.
- Los atajos (de acciones y macros) se escriben (`ctrl-alt-d`) o se graban con el
  botón de teclado junto al campo: pulsa las teclas, una segunda tecla en menos de un segundo forma una secuencia.
  Los atajos Ctrl+Alt que escriben un carácter en tu distribución (AltGr, p. ej. `ctrl-alt-q` es `@` en teclados
  alemanes) reciben una advertencia, porque en el terminal prevalece el carácter.

<img src="docs/animations/keymap.gif" width="100%" alt="Configuración > Teclado: el ajuste preestablecido de atajos cambia de Terminal de Windows a MobaXterm y luego a tmux, y las asignaciones de abajo cambian">

</details>

<details>
<summary><b>Aspecto, perfiles y configuración</b></summary>

- Claro, oscuro o el de Windows. Color de énfasis: morado Rift o uno propio.
- Fondo de la ventana: Mica, Acrílico, Sólido o una imagen de tu elección (PNG, JPEG, WebP) con controles deslizantes de desenfoque y
  atenuación. Rift guarda una copia de la imagen en su carpeta de configuración.
- Menús y ventanas emergentes al estilo de Windows 11 con navegación por teclado e indicaciones de atajos. Los números siguen
  el idioma de la interfaz (`1,5` en alemán, `1.5` en inglés).
- Perfiles: conjuntos independientes de carpetas, identidades y conexiones, por ejemplo trabajo y casa. Cambia
  desde la barra lateral; crea, cambia el nombre, duplica y elimina en Configuración > Perfiles.
- Páginas de configuración: Apariencia, Terminal, Shells locales, Conexiones, Widgets, Identidades, Teclado,
  Macros, Perfiles, Almacenamiento, Actualizaciones, Acerca de. Un cuadro de búsqueda encuentra cualquier ajuste y cada página se puede
  restablecer con un clic.
- Valores predeterminados para conexiones nuevas (puerto, usuario, keepalive), tiempo de espera de conexión, confirmación al cerrar con
  sesiones abiertas.
- Carpeta de configuración: `%APPDATA%\Rift`, cualquier carpeta que elijas (Rift mueve los archivos) o modo portátil.
- **Diez idiomas**: inglés, alemán, español, francés, portugués (Brasil), ruso, chino (simplificado y
  tradicional), japonés y coreano, según el idioma de visualización de Windows o configurado a mano.
  Todos salvo el inglés y el alemán son traducciones de IA que ningún hablante nativo ha revisado todavía.

<img src="docs/animations/background.gif" width="100%" alt="Configuración: el fondo de la ventana cambia de Sólido a Imagen, se mueven los controles deslizantes de desenfoque y atenuación, y después se ve el terminal sobre el fondo nuevo">

</details>

<details>
<summary><b>Página de bienvenida</b></summary>

- En el primer inicio: elige la herramienta de la que vienes (Terminal de Windows / OpenSSH, MobaXterm, Royal TS, PuTTY,
  XPipe, tmux) y Rift configura los atajos, copiar y pegar, el cursor y la campana en consecuencia, y ofrece
  importar sus conexiones.
- Personaliza el idioma, el tema, el color de énfasis, la fuente y el tamaño con vista previa en directo, marca las claves existentes de
  `%USERPROFILE%\.ssh` y del agente SSH en ejecución para convertirlas en identidades, elige la carpeta
  de configuración.
- Pregunta una vez por la integración del shell (Automática preseleccionada, con lo que hace y que envía un
  pequeño script a la sesión).
- Todo está preseleccionado: Entrar aplica, Esc omite. Se puede volver a abrir en Configuración > Acerca de.

</details>

## Atajos de teclado predeterminados

Ajuste preestablecido de Terminal de Windows. El valor predeterminado nunca le quita al shell las teclas Ctrl+letra simples. Todas las
asignaciones se pueden cambiar en Configuración > Teclado.

| Acción | Teclas |
|---|---|
| Paleta de comandos | Ctrl+Mayús+P |
| Conexión rápida | Ctrl+Mayús+N |
| Nueva pestaña / duplicar pestaña | Ctrl+Mayús+T / Ctrl+Mayús+D |
| Nueva pestaña de shell local | Ctrl+Mayús+L |
| Cerrar panel | Ctrl+Mayús+W |
| Pestaña siguiente / anterior | Ctrl+Tab / Ctrl+Mayús+Tab |
| Ir a las pestañas 1 a 8 | Ctrl+Alt+1 a 8 |
| Dividir a la derecha / hacia abajo | Alt+Mayús++ / Alt+Mayús+- |
| Mover el foco entre paneles | Alt+Flecha |
| Cambiar tamaño del panel | Alt+Mayús+Flecha |
| Maximizar / restaurar panel | Ctrl+Mayús+Z |
| Panel de archivos | Ctrl+Mayús+E |
| Copiar / pegar | Ctrl+Mayús+C / Ctrl+Mayús+V |
| Buscar | Ctrl+Mayús+F |
| Ejecutar macro | Ctrl+Mayús+M |
| Comando anterior / siguiente (integración del shell) | Ctrl+Flecha arriba / Ctrl+Flecha abajo |
| Historial de comandos | Ctrl+Mayús+R |
| Acercar / alejar / restablecer zoom | Ctrl++ / Ctrl+- / Ctrl+0 |
| Subir / bajar una página | Ctrl+Mayús+Re Pág / Av Pág |
| Pantalla completa | F11 |
| Configuración | Ctrl+, |

En la barra lateral: Entrar abre, Mayús+Entrar abre en una división, F2 edita, Supr elimina, Alt+Flecha arriba/abajo mueve. En una pestaña RDP,
Ctrl+Alt+Inicio devuelve el teclado a Rift.

## Modelo de seguridad

- **Los secretos nunca tocan el disco ni los registros.** Las contraseñas, las frases de contraseña de las claves y las claves privadas importadas
  están en el Administrador de credenciales de Windows (DPAPI, vinculado a tu usuario de Windows). Los archivos de configuración no contienen secretos, de modo que
  una configuración filtrada solo expone nombres de host. Los archivos de configuración se escriben de forma atómica.
- **Las claves de host se comprueban de forma estricta** con `%USERPROFILE%\.ssh\known_hosts` (compartido con OpenSSH,
  incluidas las entradas con hash, `@revoked` y `[host]:port`). Los hosts desconocidos muestran la huella digital y preguntan
  antes de confiar. Una clave modificada (también un tipo de clave modificado) o una clave revocada bloquea la conexión
  antes de la autenticación, muestra la huella digital antigua y la nueva y no escribe nada. No existe ninguna
  opción de "aceptar todo". Los certificados de servidor RDP se comprueban de la misma forma; los certificados FTPS se pueden
  fijar.
- **Bloqueo opcional con Windows Hello.** Las contraseñas y claves guardadas necesitan Windows Hello (rostro, huella digital o
  PIN) de nuevo tras N minutos de inactividad, un bloqueo de Windows o la suspensión. Desactivado de forma predeterminada. Protege contra
  alguien que esté en tu equipo desbloqueado, no contra malware que se ejecute con tu cuenta.
- **Los archivos de clave en rutas de red se rechazan de forma predeterminada.** Abrir una clave en un recurso compartido o una unidad de red
  podría enviar tus credenciales de Windows a ese servidor; un ajuste permite los recursos de confianza.
- **Las claves desbloqueadas permanecen bloqueadas de forma predeterminada.** "Recordar claves desbloqueadas" es opcional; si está activado, las claves
  descifradas se mantienen solo en memoria, hasta que Rift se cierra, y se descartan al desactivarlo.
- **Nada se ejecuta por sí solo desde una importación.** Los perfiles compartidos y las importaciones muestran los comandos de inicio,
  los reenvíos de puertos, los hosts de salto y el reenvío del agente, y los desactivan a menos que los permitas; el reenvío
  del agente nunca lo activa una importación.
- **Una configuración dañada nunca se sobrescribe en silencio.** Un archivo editado a mano o truncado se renombra a
  `*.bad-<timestamp>` y la aplicación se inicia con un banner de error.
- **Actualizaciones firmadas.** Rift consulta GitHub Releases por HTTPS (se puede desactivar). Cada versión incluye
  el instalador y un pequeño manifiesto `rift-release <version> <sha256 of installer>` firmado con una clave
  ed25519 (`ssh-keygen -Y sign`, espacio de nombres `rift-release`). La clave pública está integrada en el
  binario. Rift verifica la firma y el hash, exige una versión estrictamente más reciente (sin degradación) y no ejecuta
  nada en caso contrario. Puedes verificar una descarga por ti mismo con `ssh-keygen -Y verify`; la clave pública es
  `RELEASE_PUBKEY` en `src/update.rs`.
  Con "Instalar actualizaciones automáticamente" (activado de forma predeterminada, solo mientras la búsqueda esté activada) una versión nueva se
  descarga y verifica en segundo plano en `%LOCALAPPDATA%\Rift\updates`, un aviso ofrece
  "Reiniciar ahora" y, si no, se instala en silencio al cerrar Rift. Justo antes de que se ejecute el instalador,
  Rift bloquea el archivo y comprueba de nuevo la firma y el hash, de modo que un archivo sustituido en el disco nunca se ejecuta.
  Con el interruptor desactivado, un aviso ofrece en su lugar la instalación con un clic. Rift se reinicia por sí mismo tras
  "Reiniciar ahora" o "Instalar y reiniciar", nunca con derechos de administrador.
- **La integración del shell solo escribe un script fijo.** En modo Automática, Rift envía una línea fija del
  binario (sin datos de usuario ni salida del servidor interpolados) solo a sesiones de terminal SSH (nunca SFTP,
  FTP ni RDP), solo después de que el shell de inicio de sesión se haya identificado como bash, zsh o fish, nunca cuando hay un comando de inicio
  configurado y nunca cuando el shell ya envía marcas OSC 133. Lo que escribes durante esos
  primeros instantes se conserva en memoria (como máximo 64 KiB, nunca se registra) y se envía sin cambios cuando el shell
  está listo, de modo que no puede mezclarse con el script. Si eso no sale bien, tu entrada se envía tras unos
  segundos sin configuración; Ctrl+C omite la espera. Un inicio de sesión que pide una contraseña o cualquier otra cosa
  no recibe ningún script. Si la pantalla no muestra ningún prompt tras una configuración fallida, solo se envía la primera línea de tu
  entrada, sin Entrar, y Rift lo indica.
  El shell de otro usuario (`sudo su -`, `sudo -i`, `su - usuario`) también recibe el script, pero
  solo en una línea vacía que parezca el prompt de un shell, nunca en la pregunta de la contraseña.
  Lo que escribes hasta entonces, incluida la contraseña, va directamente al servidor y no se
  retiene ni se registra. Ese shell recibe su propio nonce, que deja de valer cuando sales de él, y
  de esos comandos solo los de root entran en el historial.
  No se escribe nada en el servidor. Automática es el valor predeterminado; puedes desactivarla en la página de bienvenida,
  en la configuración y por conexión. Las líneas de comandos que se ven por este medio se guardan
  en memoria para el selector del historial y nunca se registran. El fragmento incluye un nonce aleatorio por sesión;
  las líneas de comandos y las entradas del historial que se notifican lo necesitan, de modo que la salida del servidor o un shell anidado no puede
  introducir comandos en el historial.
  (Por eso, Bash anterior a 4.4 no tiene historial.)
  Las entradas del historial son de una sola línea, sin caracteres de control ni
  caracteres bidi invisibles, y se insertan con pegado entre corchetes. Las notificaciones de Windows omiten el comando
  a menos que lo actives.
- La clave de firma de las versiones permanece en el equipo del responsable, nunca en el repositorio ni en la CI.

## Privacidad

Rift no recopila nada y no tiene cuentas. Además de tus propias conexiones, el único acceso a la red es
la búsqueda de actualizaciones en GitHub Releases, que se puede desactivar en Configuración.

## Rendimiento

Compilación de versión en Windows 11, medianas:

| | |
|---|---|
| Arranque en frío hasta el primer fotograma, 500 conexiones en 20 carpetas | **~260 ms** (código propio de Rift: ~11 ms) |
| Inicio de sesión con clave con 50 ms de latencia hasta que el shell está listo | **~435 ms** (OpenSSH para Windows: ~540 ms) |
| Inicio de sesión con contraseña con 50 ms de latencia | **~370 ms** |
| Host cuya dirección IPv6 no responde | **~265 ms** en lugar de 2 s de tiempo de espera |
| Ida y vuelta del eco, de la tecla al búfer de pantalla | **~66 µs**, las teclas nunca esperan al terminal |
| Rendimiento de salida | **~100 MiB/s**, analizado fuera del hilo de la interfaz, dibujado con el siguiente fotograma |
| Inactivo con 5 sesiones abiertas | **~0,5 %** de un núcleo de CPU, **~25 MB** de memoria privada |
| Instalador | **9 MiB**, un exe, sin runtime que instalar |

Cómo: nada lento en la ruta de inicio, la pestaña se abre con el mismo clic que la conexión, happy
eyeballs (RFC 8305) para IPv6/IPv4, solicitudes de terminal y de shell enviadas juntas, RSA sin esperar
la lista de algoritmos del servidor, descifrado de claves fuera de los hilos de red y el cursor solo
parpadea en la ventana activa.

Todas las cifras y cómo reproducirlas: [docs/benchmarks.md](docs/benchmarks.md).

## Instalación

Descarga `Rift-Setup-<version>.exe` de la página de [Releases](https://github.com/MinecollYT/rift/releases)
y ejecútalo. Se instala por usuario en `%LOCALAPPDATA%\Programs\Rift` sin derechos de administrador (la
carpeta se puede cambiar). Al desinstalar se conserva tu configuración, a menos que marques "eliminar los ajustes".

Modo portátil: un archivo `rift.portable` junto a `rift.exe` mantiene la configuración junto al exe.

El instalador aún no tiene firma Authenticode, por lo que SmartScreen advierte en la primera descarga. Comprueba en su lugar la
firma de la versión, como se describe en [Modelo de seguridad](#modelo-de-seguridad).

Requiere Windows 11 (x64).

## Preguntas frecuentes

<details>
<summary><b>¿Puedo importar mis sesiones de PuTTY, MobaXterm o WinSCP?</b></summary>

Sí: PuTTY, MobaXterm, WinSCP, XPipe y `~/.ssh/config` (el menú de perfiles de la barra lateral o la paleta
de comandos, "Importar desde ..."). La página de bienvenida lo ofrece para la herramienta de la que vienes cuando encuentra
las sesiones de esa herramienta. Una vista previa muestra lo que se importa y lo que se omite; las contraseñas no se
traspasan.

</details>

<details>
<summary><b>¿Rift usa mi <code>known_hosts</code> y mis claves existentes?</b></summary>

Sí. Las claves de host se leen de `%USERPROFILE%\.ssh\known_hosts` y se escriben en él, el mismo archivo que usa
OpenSSH. Los archivos de clave se usan donde están (solo se guarda la ruta), y el agente OpenSSH de Windows y Pageant
funcionan como identidades.

</details>

<details>
<summary><b>¿Dónde está mi configuración y puedo sincronizarla?</b></summary>

`%APPDATA%\Rift` de forma predeterminada, cualquier carpeta que elijas en Configuración > Almacenamiento, o junto al exe en
modo portátil. Los archivos no contienen secretos, por lo que una carpeta sincronizada no es un problema; los secretos permanecen en el Administrador de
credenciales de cada equipo.

</details>

<details>
<summary><b>¿Puedo usar Rift en el trabajo?</b></summary>

Consulta [Licencia](#licencia). Rift es solo para particulares. Usarlo en el trabajo o en una empresa requiere un
acuerdo escrito aparte con el autor.

</details>

## Estado y limitaciones conocidas

Rift es joven. Está cubierto por pruebas automatizadas: manejo de la configuración, lógica de claves de host, el cliente SSH frente a un
servidor en proceso, SFTP y FTP/FTPS frente a servidores de prueba locales, emulación de terminal y bloques de
comandos, importaciones, uso compartido de perfiles, verificación de actualizaciones firmadas. Las pruebas de integración opcionales ejecutan las rutas de SSH,
SFTP, FTP/FTPS, RDP, claves e importación frente a OpenSSH, vsftpd, xrdp y puttygen reales en Docker,
y la integración del shell en bash, zsh y fish reales. Cada vista se comprobó en tres
rondas de auditoría con capturas de pantalla (en inglés y alemán, claro y oscuro).

Limitaciones:

- Solo Windows 11 x64. Sin firma Authenticode (advertencia de SmartScreen).
- La mayoría de las funciones agregadas el 2026-12-13 (paleta, conexión rápida, ventanas, shells locales, panel de archivos, pestañas
  SFTP, administrador de claves, herramientas, registro, resaltado, reenvío del agente, Windows Hello, RDP, acoplamiento,
  integración del shell), el orden por arrastrar y soltar de la barra lateral y Deshacer al eliminar (2026-12-14) tienen
  pruebas automatizadas de su lógica, pero aún no se han probado a mano con servidores reales.
- RDP: aún no se ha probado a mano con un host Windows con NLA. Sin audio, redirección de unidades, RD
  Gateway ni Kerberos; solo portapapeles de texto. Con xrdp (sin NLA), una contraseña incorrecta termina en la
  propia pantalla de inicio de sesión de xrdp, por lo que Rift no puede mostrarla como un error de autenticación (con Windows y NLA sí).
- Integración del shell: la marca de un comando se descarta cuando al estrechar la ventana se corta la celda marcada.
  bash no informa de la línea de comandos en sí, por lo que Rift la lee de la pantalla; con una configuración regional incorrecta
  en el servidor, una línea ajustada puede quedar cortada.
- Panel de archivos: aún no se pueden cargar ni descargar carpetas.
- Las divisiones y pestañas al mismo servidor abren cada una su propia conexión SSH.
- Importación desde Royal TS y mRemoteNG: todavía no (necesitan archivos de exportación). Sin sincronización en la nube (por diseño).
- `cargo audit` no informa de vulnerabilidades. Solo avisa de crates transitivos: sin mantenimiento
  `atomic-polyfill`, `instant`, `paste`, `pin-utils`, `rustls-pemfile`, `ttf-parser`, `zbus_names`,
  `zvariant`, `zvariant_derive` (sobre todo a través de GPUI), y avisos de unsoundness para `heapless` 0.7 (a través de
  la compatibilidad con tarjetas inteligentes de IronRDP).

## Compilar desde el código fuente

Necesitas Windows 11, la cadena de herramientas estable de Rust (rustup la elige a partir de `rust-toolchain.toml`) y las
MSVC Build Tools con un SDK de Windows. Compilar para tu propio uso personal está permitido. Distribuir compilaciones
o versiones modificadas no está permitido (consulta [Licencia](#licencia)).

```
cargo build --release
cargo test
```

Servidores de prueba para experimentar:

- `cargo run --example echo_server` inicia un servidor de prueba SSH local en el puerto 2222 (contraseña `test`).
- `cargo run --example demo_server` es el servidor detrás de las capturas de pantalla: escucha en 127.0.0.2
  a 127.0.0.5 puerto 22, acepta cualquier usuario con la contraseña `test` o cualquier clave, responde a unos pocos comandos
  (`fastfetch`, `htop`, `df -h`, `git pull`, ...) con marcas de integración del shell, alimenta los widgets
  del servidor y sirve una pequeña raíz web falsa por SFTP.
- `scripts/audit-tour.ps1 -Out <folder> -Readme` reconstruye las capturas de pantalla del README con un perfil de demostración
  en una configuración portátil aislada (función `audit-tour` solo para desarrollo, nunca en las compilaciones de versión). Con
  `-Lang de` toma las imágenes en alemán para `docs/screenshots/de/`. Sin
  `-Readme` captura cada vista para una comprobación visual.
- `scripts/docker-tests.ps1` ejecuta las pruebas de integración frente a OpenSSH, vsftpd, xrdp y
  puttygen reales en Docker (opcional, requiere Docker, aproximadamente 1 min; después elimina sus contenedores).

## Créditos

Construido sobre [GPUI](https://www.gpui.rs/), [gpui-component](https://github.com/longbridge/gpui-kit),
[russh](https://github.com/warp-tech/russh), [alacritty_terminal](https://github.com/alacritty/alacritty),
[IronRDP](https://github.com/Devolutions/IronRDP) y muchos otros crates de código abierto. Licencias y
fuentes: [THIRD_PARTY.md](THIRD_PARTY.md); el instalador agrega cada texto de licencia como
`THIRD_PARTY_LICENSES.txt`; Configuración > Acerca de abre los archivos de licencia. Rift no copia código de proyectos GPL ni AGPL. El aspecto está inspirado en
[Arke](https://github.com/Koimsurai/Arke) y reconstruido desde cero.

## Licencia

[PolyForm Strict 1.0.0](LICENSE): solo uso personal. No puedes modificar ni redistribuir el código ni
el programa. Todos los demás derechos reservados. El uso comercial solo es posible mediante un acuerdo escrito aparte;
contacta con el autor a través de [GitHub](https://github.com/MinecollYT).

## Aviso sobre IA

Rift está hecho con Claude, pero probado por un humano normal :)
