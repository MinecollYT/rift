<p align="center"><img src="docs/icons/final/rift.svg" width="96" alt="Logo de Rift"></p>

<h1 align="center">Rift</h1>

<p align="center"><b>Un gestionnaire de connexions natif pour Windows 11 : SSH, SFTP, FTP/FTPS, RDP et shells locaux.</b><br>
Rendu par le GPU, écrit en Rust. Un seul petit exe, sans Electron, sans cloud.</p>

<p align="center">
  <a href="https://github.com/MinecollYT/rift/releases"><img src="https://img.shields.io/github/v/release/MinecollYT/rift?label=release&color=7c3aed" alt="Dernière version"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-7c3aed" alt="Windows 11 x64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-PolyForm%20Strict%201.0.0-7c3aed" alt="Licence : PolyForm Strict 1.0.0"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · <b>Français</b> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.ru.md">Русский</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/hero-light.png">
  <img src="docs/screenshots/hero.png" alt="Fenêtre principale de Rift : des dossiers de connexions dans la barre latérale avec des widgets de serveur en dessous, trois onglets, dont l’onglet actif est fractionné en un terminal SSH affichant fastfetch et le panneau de fichiers SFTP du même serveur">
</picture>

<div align="center">

### Téléchargement

**[Rift-Setup.exe de la dernière version](https://github.com/MinecollYT/rift/releases/latest)** · Windows 11 x64 · s’installe par utilisateur, sans droits d’administrateur

</div>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>~260 ms</h3>du démarrage à froid à la première image<br><sub>avec 500 connexions dans 20 dossiers</sub></td>
    <td align="center" width="25%"><h3>~435 ms</h3>connexion par clé avec 50 ms de latence<br><sub>OpenSSH pour Windows : ~540 ms</sub></td>
    <td align="center" width="25%"><h3>0</h3>secret dans les fichiers de configuration<br><sub>Gestionnaire d’informations d’identification de Windows uniquement</sub></td>
    <td align="center" width="25%"><h3>0</h3>télémétrie, compte<br>ou cloud<br><sub>seulement une recherche de mises à jour, désactivable</sub></td>
  </tr>
</table>

## Pourquoi Rift

- **Une seule fenêtre pour toutes les façons d’accéder à une machine.** Terminaux SSH, panneaux de fichiers SFTP et FTP, bureaux
  RDP, shells locaux et petits outils réseau, côte à côte dans des onglets et des volets.
- **C’est rapide, et mesurable.** Environ 260 ms jusqu’à la première image avec 500 connexions et une connexion par clé
  environ 100 ms plus rapide qu’OpenSSH avec 50 ms de latence. Voir [Performances](#performances).
- **Les secrets restent là où Windows les garde.** Mots de passe, phrases secrètes et clés importées vivent dans le
  Gestionnaire d’informations d’identification de Windows. La configuration contient des noms d’hôte, pas d’identifiants.
- **Les clés d’hôte sont traitées strictement.** Les clés inconnues sont affichées avant que vous les approuviez, les clés modifiées bloquent
  la connexion. Rien ne permet de désactiver cela.
- **Il s’adapte aux outils que vous connaissez déjà.** Importez depuis `~/.ssh/config`, PuTTY, MobaXterm, WinSCP et
  XPipe, et partez d’un préréglage de raccourcis Windows Terminal, MobaXterm, Royal TS, PuTTY ou tmux.

## Fonctionnalités

<table>
  <tr>
    <td width="50%" valign="top"><a href="docs/animations/connect-hostkey.gif"><img src="docs/screenshots/connect.png" alt="Ouverture de web-01 : la boîte de dialogue de clé d’hôte inconnue affiche l’empreinte SHA256 de 127.0.0.2:22 avec Annuler et Approuver et se connecter"></a><br><b>Connexion</b><br>L’onglet s’ouvre au même clic ; une clé d’hôte inconnue affiche d’abord son empreinte. <a href="docs/animations/connect-hostkey.gif">Voir l’animation</a>.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/connection-editor.png" alt="Éditeur de connexion pour web-02 : protocole SSH avec une courte aide, hôte, port, identité enregistrée, dossier, étiquette de couleur et icône, hôte de rebond bastion et une redirection de port locale 8080 vers 127.0.0.1:80"><br><b>Éditeur de connexion</b><br>SSH, SFTP, FTP, FTPS et RDP, avec hôtes de rebond et redirections de ports.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-gutter.png" alt="Terminal avec une barre colorée à gauche de chaque commande : verte pour ls, git pull, uptime et df, rouge pour cat /etc/shadow qui a échoué avec Permission denied"><br><b>Blocs de commande</b><br>Barre verte en cas de succès, rouge pour une commande en échec ; code de sortie et durée au survol.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-sticky.png" alt="Dans la longue sortie de journalctl, la ligne de commande reste épinglée en haut avec Exit 0 à droite"><br><b>En-tête de commande fixe</b><br>La commande reste en haut pendant que vous parcourez sa sortie.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-history.png" alt="Sélecteur d’historique des commandes au-dessus du terminal, listant journalctl -u nginx -n 80, df -h, uptime, cat /etc/shadow, git pull et ls -la, avec l’indication Entrée : insérer à l’invite, Maj+Entrée : exécuter"><br><b>Historique des commandes</b><br>Ctrl+Maj+R liste les commandes passées ; Entrée insère, Maj+Entrée exécute.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/file-permissions-light.png" alt="Thème clair : onglet SFTP de la connexion shop files dans /var/www/shop avec les colonnes taille, modifié, autorisations, propriétaire et groupe, et la boîte de dialogue des autorisations de deploy.sh avec octal 750, cases lecture/écriture/exécution et listes déroulantes de propriétaire et de groupe"><br><b>Panneau de fichiers</b><br>SFTP, FTP et FTPS à côté du terminal ou dans leur propre onglet.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/rdp.png" alt="Onglet RDP de office-pc demandant le nom d’utilisateur et le mot de passe, avec Annuler et Se connecter"><br><b>Bureau à distance</b><br>Client RDP propre à Rift ; le certificat du serveur est vérifié comme une clé d’hôte.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/docking.png" alt="Le volet de terminal web-01 est glissé au-dessus du panneau de fichiers ; la moitié droite du volet cible est mise en évidence comme zone de dépôt"><br><b>Ancrage</b><br>Déposez des onglets et des volets sur n’importe quel côté d’un volet, ou dans leur propre fenêtre.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/key-manager.png" alt="Paramètres > Identités : l’identité de la clé de déploiement et la liste des clés SSH avec une clé développée : type, commentaire, empreintes SHA256 et MD5, fichier, randomart et boutons pour copier, enregistrer au format RFC 4716 ou PuTTY, changer la phrase secrète ou le commentaire, ajouter à l’agent et copier vers le serveur"><br><b>Gestionnaire de clés</b><br>Chaque clé avec ses empreintes et son randomart ; générer, convertir, copier vers un serveur.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/macro-confirm.png" alt="Boîte de dialogue de confirmation Exécuter Restart nginx ? saisi dans web-01 et web-02, affichant les deux lignes avec un symbole Entrée à la fin de chacune, Annuler et Exécuter"><br><b>Macros</b><br>Commandes enregistrées pour une ou plusieurs sessions, affichées exactement avant leur exécution.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/settings-widgets.png" alt="Paramètres > Widgets : CPU 2 s, RAM 10 s, Disques 1 min, Charge 10 s, Réseau 2 s, Disponibilité 1 min et Système 5 min, chacun avec un emplacement (barre latérale ou barre d’état), un commutateur et des flèches pour réordonner"><br><b>Widgets de serveur</b><br>CPU, RAM, disques, réseau et plus, lus via la connexion SSH ouverte.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/import-preview.png" alt="Aperçu de l’importation depuis MobaXterm : quatre sessions (SSH, RDP, FTP et une dans Work / Lab) seront importées, une session VNC est ignorée car Rift ne gère pas VNC ; les mots de passe enregistrés ne sont pas importés"><br><b>Importation</b><br>Depuis ssh config, PuTTY, MobaXterm, WinSCP et XPipe, avec un aperçu.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/command-palette.png" alt="Palette de commandes au-dessus de la fenêtre principale listant les entrées Se connecter pour chaque connexion enregistrée avec leurs hôtes et les entrées Se connecter dans un volet à droite"><br><b>Palette de commandes</b><br>Recherche approximative parmi les connexions, macros, actions d’onglet et paramètres.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/welcome.png" alt="Page d’accueil, vue Personnaliser : d’où venez-vous (Windows Terminal), importer les connexions depuis ~/.ssh/config, langue, thème, couleur d’accentuation, police du terminal et taille de police avec un aperçu en direct"><br><b>Page d’accueil</b><br>Choisissez l’outil dont vous venez et Rift reprend ses raccourcis et son copier-coller.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-port-check.png" alt="Onglet Outils, vérification de ports de 127.0.0.2 pour 22, 80, 443, 3306, 5432 et 8080 : 22 ouvert (ssh), les autres fermés"><br><b>Vérification de ports</b><br>Listes et plages, ouvert, fermé et filtré avec les noms de service.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-passphrase.png" alt="Générateur de mots de passe en mode phrase secrète : six mots avec majuscule initiale et un chiffre, environ 68 bits d’entropie"><br><b>Générateur de mots de passe et de phrases secrètes</b><br>Le presse-papiers est de nouveau effacé après 30 s (configurable).</td>
  </tr>
</table>

- **Connexions** : SSH, SFTP, FTP, FTPS et RDP dans des dossiers avec étiquettes de couleur et icônes, triés par nom
  ou par glisser-déposer, hôtes de rebond chaînés, redirections de ports locales, distantes et SOCKS5.
- **Terminal** : onglets et volets, truecolor, recherche dans l’historique de défilement, règles de surlignage, journaux de session et
  shells locaux (PowerShell, cmd, WSL).
- **Intégration du shell** : blocs de commande via OSC 133, navigation entre les invites, notification à la fin d’une
  commande longue.
- **Fichiers** : panneaux SFTP, FTP et FTPS avec file de transferts, envois sûrs, autorisations, modification dans votre
  propre éditeur, suivi du dossier du shell.
- **Bureau à distance** : RDP avec TLS et NLA, adapté à l’onglet, clavier complet, presse-papiers texte dans les deux sens.
- **Ancrage et fenêtres** : n’importe quel contenu dans n’importe quel volet, glisser pour fractionner ou fusionner, fenêtres détachables.
- **Outils** : vérification de ports, ping TCP et ICMP, résolution DNS, générateur de mots de passe et de phrases secrètes.
- **Clés et identités** : connexions réutilisables, gestionnaire de clés façon PuTTYgen, conversion `.ppk`,
  `ssh-copy-id`, agent OpenSSH de Windows ou Pageant, transfert d’agent sur demande.
- **Macros** : par connexion, par dossier ou globales, avec espaces réservés et une étape de confirmation facultative.
- **Widgets de serveur** : statistiques de serveurs Linux dans la barre latérale ou la barre d’état, rien à installer sur le
  serveur.
- **Importation et partage** : depuis ssh config, PuTTY, MobaXterm, WinSCP et XPipe ; exportation de profil,
  éventuellement chiffrée.
- **Connexion rapide et raccourcis** : `user@host` depuis un champ ou la palette, liens `ssh://` sur demande, cinq
  préréglages de raccourcis, chaque touche réassignable.
- **Apparence et paramètres** : clair, sombre, couleur d’accentuation, Mica, Acrylic ou une image d’arrière-plan, profils,
  mode portable, dix langues d’interface.

[Toutes les fonctionnalités en détail](#toutes-les-fonctionnalités) · [Raccourcis par défaut](#raccourcis-par-défaut) · [Modèle de sécurité](#modèle-de-sécurité)

## Toutes les fonctionnalités

Cliquez sur un domaine pour le développer.

<details>
<summary><b>Connexions et protocoles</b></summary>

- Types de connexion : **SSH** (terminal), **SFTP** (panneau de fichiers uniquement), **FTP**, **FTPS** (explicite et
  implicite) et **RDP**. Les shells locaux s’ouvrent depuis le menu + (voir Terminal).
- Barre latérale avec dossiers et sous-dossiers, étiquettes de couleur (9 couleurs) et une zone de recherche qui filtre au fil de
  la saisie et conserve le chemin de dossier de chaque résultat.
- Tri par nom ou dans votre propre ordre : faites glisser connexions et dossiers au-dessus, en dessous ou dans un dossier
  (Alt+Haut/Bas, « Déplacer vers un dossier... » dans le menu contextuel), avec Annuler dans la notification. L’ordre
  est inclus dans l’exportation du profil.
- Supprimer une connexion ou un dossier affiche une notification avec Annuler : l’entrée revient au même endroit
  avec tous ses paramètres, un dossier récupère son contenu, les mots de passe et phrases secrètes enregistrés sont conservés
  jusqu’à la disparition de la notification.
- Icônes pour les connexions et les dossiers : environ 240 au choix (symboles Lucide plus logos de systèmes et de services
  comme Debian, Proxmox, Docker ou PostgreSQL), consultables en anglais et dans la langue de l’interface, teintées de la couleur de
  l’étiquette. La barre latérale et les onglets les affichent.
- Un double-clic ou Entrée ouvre une connexion dans un nouvel onglet, Maj+Entrée l’ouvre dans un volet à côté du
  volet actuel. « Tout ouvrir » sur un dossier ouvre chacune de ses connexions dans des onglets.
- Menu contextuel : ouvrir, ouvrir dans un volet à droite ou en dessous, modifier (F2), dupliquer, supprimer (Suppr), nouvelle
  connexion, nouveau dossier, modifier le dossier (nom et icône), changer l’icône. Supprimer un dossier remonte son
  contenu d’un niveau, aucune connexion n’est perdue.
- Champs d’une connexion : nom, hôte, port, identifiants, dossier, étiquette de couleur, icône, note, commande de démarrage
  (exécutée après la connexion), intervalle keepalive, hôte de rebond, redirections de ports, transfert d’agent et mode
  d’intégration du shell. L’éditeur affiche une courte aide par protocole et seulement les champs que ce protocole utilise.
- Hôtes de rebond (ProxyJump), également chaînés. Chaque étape vérifie sa propre clé d’hôte et se connecte avec sa propre
  identité. Un hôte de rebond supprimé ou défectueux affiche une icône d’avertissement avec le motif.
- Redirection de ports par connexion : locale (`-L`), distante (`-R`) et SOCKS5 dynamique (`-D`).
- L’onglet s’ouvre au même clic et affiche « Connexion à ... » jusqu’à ce que le shell soit prêt. Une session en échec
  ou interrompue affiche le motif avec Se reconnecter, Fermer et Modifier la connexion.
- Pastilles de joignabilité facultatives dans la barre latérale (Paramètres > Connexions > Outils).

</details>

<details>
<summary><b>Terminal</b></summary>

- Onglets et volets fractionnés dans n’importe quelle disposition (fractionner à droite, vers le bas), déplacer le focus et redimensionner les volets au
  clavier, dupliquer un onglet, aller à l’onglet 1 à 8.
- 256 couleurs et truecolor, texte large et non ASCII (tréma, CJK, emoji), programmes plein écran comme
  vim et htop, historique de défilement, zoom par volet, plein écran (F11).
- Recherche dans la sortie et l’historique de défilement (Ctrl+Maj+F) : respect de la casse, expressions régulières, nombre de résultats, tous les
  résultats mis en évidence.
- Copier-coller façon Windows Terminal (sélection, Ctrl+Maj+C / V, Ctrl+C sans sélection envoie
  SIGINT, menu contextuel) ou façon PuTTY (la sélection copie, le clic droit colle).
- Famille de police, taille et hauteur de ligne, style du curseur (barre, bloc, soulignement) et clignotement, longueur de
  l’historique de défilement, sonnerie (désactivée, flash, son).
- Règles de surlignage : mots ou expressions régulières dans une couleur de votre choix (préréglages erreur, avertissement et
  réussite). Affichage uniquement, la copie et la recherche voient le texte brut.
- Journaux de session comme PuTTY : par connexion ou pour toutes les sessions, démarrage et arrêt depuis le menu contextuel
  de l’onglet, texte brut (couleurs supprimées) ou brut. Les invites de connexion propres à Rift n’arrivent jamais dans le
  journal, mais la saisie renvoyée en écho si. Un onglet en cours d’enregistrement affiche un point rouge pulsant (fixe quand les animations
  Windows sont désactivées ; aussi dans l’en-tête du volet en cas de fractionnement), son infobulle indique le fichier.
- Onglets de shell local : PowerShell 7, Windows PowerShell, cmd, chaque distribution WSL et vos propres profils
  (programme, arguments, dossier de démarrage, environnement). Ctrl+Maj+L ouvre celui par défaut ; fractionnements,
  recherche, surlignage et copier-coller fonctionnent comme dans les onglets SSH.

</details>

<details>
<summary><b>Intégration du shell</b></summary>

L’intégration du shell utilise OSC 133, les mêmes repères que VS Code, Windows Terminal et iTerm2, et transforme
la sortie en blocs de commande :

- Une barre colorée à gauche de chaque commande (verte si tout va bien, rouge en cas d’erreur), code de sortie et durée au survol, un clic
  sur la barre sélectionne la sortie.
- La commande reste épinglée en haut pendant que vous parcourez sa longue sortie ; un clic y mène.
- Ctrl+Haut / Ctrl+Bas passe d’une invite à l’autre. Copiez une commande ou sa sortie depuis le menu contextuel,
  la palette ou une touche.
- Sélecteur d’historique des commandes (Ctrl+Maj+R) : Entrée insère, Maj+Entrée exécute. Conservé en mémoire uniquement.
- Corrections pour les commandes en échec : après `gti status`, un petit `git status` apparaît à côté du curseur.
  Tab ou un clic l’insère, Échap ou continuer à saisir le masque ; il ne s’exécute jamais tout seul. Calculé sur votre
  PC à partir de règles intégrées (inspiré de [thefuck](https://github.com/nvbn/thefuck)), désactivable.<br>
  <img src="docs/screenshots/command-fix.png" alt="Terminal de build-01 : gti pull a échoué avec command not found et porte une barre rouge, à côté du curseur de la nouvelle invite une petite boîte propose git pull avec l’indication de la touche Tab" width="720">
- Une notification quand une commande longue (10 s par défaut) se termine alors que son onglet n’est pas visible ; un clic
  active le volet.
- Configuration, globale et par connexion : Automatique (par défaut ; Rift envoie un petit script d’une ligne dans la
  session après la connexion pour bash, zsh et fish ; rien n’est écrit sur le serveur, cela active aussi
  le suivi du dossier), Désactivée, ou Manuelle (lignes à copier dans `.bashrc`, `.zshrc`, `config.fish`). Les shells qui
  envoient déjà les repères (starship, configuration de VS Code) n’ont besoin de rien. Les onglets PowerShell locaux l’ont aussi,
  avec un commutateur propre ; cmd n’est pas pris en charge.
  Automatique couvre aussi le shell d’un autre utilisateur que vous y ouvrez avec `sudo su -`,
  `sudo -i` ou `su - utilisateur`.
  Bash avant 4.4 ne signale pas le début d’une commande : dans un tel shell, il n’y a donc ni
  historique des commandes, ni corrections, ni configuration après un changement d’utilisateur.

</details>

<details>
<summary><b>Fichiers : SFTP, FTP et FTPS</b></summary>

- Panneau de fichiers pour les onglets SSH (Ctrl+Maj+E) : SFTP via la même connexion, à côté du terminal.
- Connexions SFTP en onglets de fichiers uniquement : la connexion SSH complète (clés, agent, hôtes de rebond, vérification de la clé d’hôte),
  sans terminal. Connexion rapide avec `sftp://`.
- FTPS (explicite et implicite) et FTP simple en onglets de fichiers uniquement. Le FTP simple avertit d’abord (toujours, une fois
  par démarrage ou jamais, plus « Ne plus demander pour cette connexion »). Les certificats FTPS peuvent être épinglés
  (mode souple ou strict).
- Parcourir, trier, renommer, supprimer, nouveau dossier, envoi par glisser-déposer, téléchargement, file de transferts avec
  progression et annulation. Les envois passent d’abord par un fichier `.rift-part`, donc un envoi en échec ne détruit jamais
  l’ancien fichier.
- Boîte de dialogue des autorisations (octal ou cases à cocher, setuid/setgid/sticky, aussi récursive pour les dossiers) avec
  propriétaire et groupe (SFTP), plus des colonnes de propriétaire, de groupe et d’autorisations. FTP utilise `SITE CHMOD`. Une
  modification récursive ne suit jamais un lien qui aurait été substitué entre-temps.
- Barre d’outils avec les actions courantes ; dans un volet étroit, elles passent dans un menu de débordement.
- Ouvrir un fichier distant dans votre éditeur : Rift le renvoie à l’enregistrement et demande d’abord confirmation si la copie du serveur
  a changé. Seuls les types de texte brut vont dans l’application par défaut, tout le reste s’ouvre dans le Bloc-notes.
- Suivre le dossier : le panneau suit le dossier courant du shell (OSC 7, commutateur dans la barre d’outils ; Rift
  affiche la ligne à ajouter à votre shell ou la configure avec l’intégration du shell sur Automatique).

</details>

<details>
<summary><b>Bureau à distance (RDP)</b></summary>

- Les connexions RDP s’ouvrent en onglets, avec le client propre à Rift (IronRDP) : TLS et NLA/CredSSP, utilisateur, mot de passe
  et domaine issus des identités ou d’identifiants propres, adapté à l’onglet (le bureau distant suit la taille de
  l’onglet) ou taille fixe.
- Le certificat du serveur est vérifié comme une clé d’hôte SSH : un certificat inconnu demande avec son empreinte, un
  certificat modifié bloque.
- Le clavier (touche Windows et AltGr comprises) et la souris vont au bureau distant tant qu’il a le focus ;
  Ctrl+Alt+Origine rend le clavier à Rift, Ctrl+Alt+Suppr est un bouton. Presse-papiers texte dans les deux sens.

</details>

<details>
<summary><b>Ancrage et fenêtres</b></summary>

- N’importe quel contenu dans n’importe quel volet : terminaux SSH et locaux, bureaux RDP, panneaux de fichiers SFTP/FTP, les outils
  et les paramètres, chacun dans son propre volet avec son propre titre. Ouvrez-les dans un volet fractionné (menu de la barre latérale,
  palette, menu déroulant +).
- Faites glisser un onglet, ou un volet par son en-tête, sur un volet et déposez-le sur un côté (fractionnement à cet endroit) ou au milieu
  (à côté). Déposez un volet sur la barre d’onglets pour qu’il ait son propre onglet, sur un autre onglet pour le rejoindre. Faites glisser les séparateurs
  pour redimensionner (double-clic : 50/50), agrandissez un volet dans son onglet (Ctrl+Maj+Z), échangez des volets depuis
  la palette. Les sessions continuent de s’exécuter pendant leur déplacement.
- Fenêtres détachables : faites glisser un onglet ou un volet hors de la fenêtre vers sa propre fenêtre, ou vers une autre fenêtre
  Rift (aussi dans les menus contextuels et la palette). Les terminaux et RDP passent d’une fenêtre à l’autre ;
  les panneaux de fichiers, les outils et les paramètres restent dans leur fenêtre.

</details>

<details>
<summary><b>Outils</b></summary>

- Onglet Outils : vérification de ports (listes et plages, avec un avertissement de ne scanner que vos propres hôtes), ping
  TCP et ICMP, résolution DNS, générateur de mots de passe et générateur de phrases secrètes (liste de mots EFF).
- Les mots de passe copiés sont retirés du presse-papiers après un délai défini (30 s par défaut, 0 = jamais).

</details>

<details>
<summary><b>Clés et identités</b></summary>

- Une identité est une connexion réutilisable : un nom d’utilisateur avec un mot de passe, une clé privée ou l’agent SSH. Les connexions
  en choisissent une, ou utilisent leur propre nom d’utilisateur et leur propre méthode de connexion. Un nom d’utilisateur vide est demandé à la connexion.
- Mots de passe : enregistrés dans le Gestionnaire d’informations d’identification de Windows ou demandés à chaque connexion.
- Clés : importer un fichier, coller une clé (OpenSSH ou PEM), en générer une, ou pointer vers un fichier de clé sur le disque
  (seul le chemin est enregistré). Phrase secrète enregistrée facultative. Copiez la clé publique en un clic.
- Gestionnaire de clés façon PuTTYgen (Paramètres > Identités) : chaque clé dans `~/.ssh`, dans les identités et dans
  l’agent, avec type, bits, empreintes SHA256/MD5 et randomart. Générez des clés Ed25519, ECDSA ou RSA,
  changez la phrase secrète ou le commentaire, ajoutez à l’agent, créez une identité.
- Conversion : PuTTY `.ppk` (v2, v3) vers OpenSSH et inversement, PEM/PKCS#8 vers OpenSSH, clé publique au format OpenSSH
  ou RFC 4716. L’importation PuTTY convertit les clés `.ppk` à la demande.
- Copier une clé publique vers un serveur (comme `ssh-copy-id`) via un onglet ouvert, sans doublons.
- Agent SSH : agent OpenSSH de Windows ou Pageant, éventuellement limité à une clé publique.
- Transfert d’agent (`ssh -A`) : par connexion, désactivé par défaut, uniquement vers la cible (jamais vers les hôtes de
  rebond). Root sur ce serveur peut utiliser vos clés tant que vous êtes connecté ; l’éditeur le signale. L’exportation de profil
  et l’importation ssh config ne l’activent jamais.
- « Mémoriser les clés déverrouillées » facultatif : une clé déverrouillée une fois reste déchiffrée en mémoire jusqu’à la fermeture de Rift,
  donc les connexions suivantes sautent la demande de phrase secrète. Désactivé par défaut, jamais écrit sur le disque.

</details>

<details>
<summary><b>Macros</b></summary>

- Commandes enregistrées par connexion, par dossier ou globales, saisies dans la session depuis la barre d’onglets, le
  menu contextuel, la palette, Ctrl+Maj+M ou leur propre raccourci.
- Espaces réservés (`{host}`, `{user}`, `{input:...}`), envoi possible à plusieurs sessions à la fois.
- « Demander avant d’exécuter » par macro : affiche le texte exact qui sera saisi, avec Entrée, espaces de fin
  et caractères cachés rendus visibles, ainsi que les sessions cibles, et attend Exécuter. Les macros contenant
  des caractères de contrôle demandent toujours.

</details>

<details>
<summary><b>Widgets de serveur</b></summary>

- CPU avec historique, RAM et swap, charge, disques, réseau, disponibilité et système d’exploitation du serveur de l’onglet actif,
  plus vos propres widgets de commande, dans la barre latérale ou une barre d’état.
- Lus via la connexion SSH ouverte, rien à installer sur le serveur. Serveurs Linux uniquement.
- Chaque widget intégré a son propre intervalle d’actualisation (de 1 s à 5 min) ; les valeurs à échéance partagent une commande par
  cycle. Seul le serveur de l’onglet actif est interrogé, et seulement tant que Rift n’est pas réduit.

</details>

<details>
<summary><b>Importation et partage</b></summary>

- Importation depuis `~/.ssh/config` (avec Include, motifs Host, ProxyJump, et LocalForward /
  RemoteForward / DynamicForward comme redirections de ports lorsqu’ils sont cochés dans l’aperçu) et depuis les sessions
  PuTTY, avec un aperçu de ce qui est importé et de ce qui est ignoré, et pourquoi.
- Importation directe depuis MobaXterm, WinSCP et XPipe installés (sans fichier d’exportation) : sessions SSH, SFTP, RDP, FTP
  et FTPS avec leurs dossiers, fichiers de clé et hôtes de rebond (passerelles, tunnels). Les mots de passe ne sont
  jamais lus ; Rift les demande à la première connexion. Les entrées de menu ne s’affichent que si les données de
  l’application sont trouvées.
- Exportation de profil vers un fichier pour le partager, éventuellement chiffrée avec un mot de passe (Argon2id +
  XChaCha20-Poly1305) et éventuellement avec les secrets enregistrés. L’importation montre ce qui s’exécuterait tout seul
  (commandes de démarrage, redirections de ports, hôtes de rebond, transfert d’agent) et le désactive sauf si vous
  l’autorisez.

</details>

<details>
<summary><b>Connexion rapide, liens, palette de commandes, raccourcis</b></summary>

- Palette de commandes (Ctrl+Maj+P dans tous les préréglages) : recherche approximative parmi les connexions, macros, actions d’onglet et de volet,
  pages de paramètres, importation/exportation, thème et langue. Saisir `user@host` propose de se connecter.
- Connexion rapide : saisissez `user@host:port` dans le champ au-dessus de la recherche de la barre latérale (Ctrl+Maj+N) et
  appuyez sur Entrée. Même vérification de clé d’hôte et mêmes invites que les connexions enregistrées ; l’onglet propose « Enregistrer comme
  connexion ». Les 10 dernières cibles sont conservées (sans secrets).
- Liens `ssh://` : facultatifs, désactivés par défaut (Paramètres > Connexions). Un lien ne se connecte jamais tout
  seul, il demande d’abord et propose une connexion enregistrée correspondante. Un Rift en cours d’exécution reçoit le lien.
- Préréglages de raccourcis : Windows Terminal (par défaut), MobaXterm, Royal TS, PuTTY et tmux (préfixe Ctrl+B,
  séquences comme `ctrl-b c`). Ce que définit chaque préréglage et d’où viennent les valeurs :
  [docs/presets.md](docs/presets.md).
- Chaque raccourci peut être modifié ou supprimé ; vos modifications restent prioritaires sur le préréglage. Les conflits sont
  signalés, les associations modifiées peuvent être réinitialisées une à une.
- Les raccourcis (actions et macros) se saisissent (`ctrl-alt-d`) ou s’enregistrent avec le bouton
  clavier à côté du champ : appuyez sur les touches, une seconde touche dans la seconde qui suit forme une séquence.
  Les raccourcis Ctrl+Alt qui saisissent un caractère sur votre disposition (AltGr, p. ex. `ctrl-alt-q` donne `@` sur les claviers
  allemands) reçoivent un avertissement, car le caractère l’emporte dans le terminal.

<img src="docs/animations/keymap.gif" width="100%" alt="Paramètres > Clavier : le préréglage de raccourcis passe de Windows Terminal à MobaXterm puis à tmux, les associations en dessous changent">

</details>

<details>
<summary><b>Apparence, profils et paramètres</b></summary>

- Clair, sombre ou comme Windows. Couleur d’accentuation : violet Rift ou la vôtre.
- Arrière-plan de la fenêtre : Mica, Acrylic, Uni, ou une image de votre choix (PNG, JPEG, WebP) avec curseurs de flou et
  d’assombrissement. Rift conserve une copie de l’image dans son dossier de configuration.
- Menus et fenêtres contextuelles dans le style de Windows 11 avec navigation au clavier et indications de raccourcis. Les nombres suivent
  la langue de l’interface (`1,5` en allemand, `1.5` en anglais).
- Profils : des ensembles distincts de dossiers, d’identités et de connexions, par exemple travail et maison. Changez
  depuis la barre latérale ; créez, renommez, dupliquez et supprimez dans Paramètres > Profils.
- Pages de paramètres : Apparence, Terminal, Shells locaux, Connexions, Widgets, Identités, Clavier,
  Macros, Profils, Stockage, Mises à jour, À propos. Une zone de recherche trouve n’importe quel paramètre, et chaque page peut être
  réinitialisée en un clic.
- Valeurs par défaut des nouvelles connexions (port, utilisateur, keepalive), délai de connexion, confirmation de fermeture avec des
  sessions ouvertes.
- Dossier de configuration : `%APPDATA%\Rift`, n’importe quel dossier de votre choix (Rift déplace les fichiers) ou mode portable.
- **Dix langues** : anglais, allemand, espagnol, français, portugais (Brésil), russe, chinois (simplifié et traditionnel),
  japonais et coréen, selon la langue d’affichage de Windows ou réglées à la main. Toutes sauf l’anglais et l’allemand sont des
  traductions automatiques qu’aucun locuteur natif n’a encore relues.

<img src="docs/animations/background.gif" width="100%" alt="Paramètres : l’arrière-plan de la fenêtre passe de Uni à Image, les curseurs de flou et d’assombrissement sont déplacés, puis le terminal sur le nouvel arrière-plan">

</details>

<details>
<summary><b>Page d’accueil</b></summary>

- Au premier démarrage : choisissez l’outil dont vous venez (Windows Terminal / OpenSSH, MobaXterm, Royal TS, PuTTY,
  XPipe, tmux) et Rift règle les raccourcis, le copier-coller, le curseur et la sonnerie en conséquence, et propose
  d’importer ses connexions.
- Personnalisez la langue, le thème, la couleur d’accentuation, la police et sa taille avec un aperçu en direct, cochez les clés existantes de
  `%USERPROFILE%\.ssh` et de l’agent SSH en cours d’exécution pour en faire des identités, choisissez le dossier de
  configuration.
- Pose une seule fois la question de l’intégration du shell (Automatique présélectionné, avec ce qu’elle fait et le fait qu’elle envoie un
  petit script dans la session).
- Tout est présélectionné : Entrée applique, Échap ignore. On peut la rouvrir dans Paramètres > À propos.

</details>

## Raccourcis par défaut

Préréglage Windows Terminal. Par défaut, les simples touches Ctrl+lettre ne sont jamais retirées au shell. Toutes les
associations peuvent être modifiées dans Paramètres > Clavier.

| Action | Touches |
|---|---|
| Palette de commandes | Ctrl+Maj+P |
| Connexion rapide | Ctrl+Maj+N |
| Nouvel onglet / dupliquer l’onglet | Ctrl+Maj+T / Ctrl+Maj+D |
| Nouvel onglet de shell local | Ctrl+Maj+L |
| Fermer le volet | Ctrl+Maj+W |
| Onglet suivant / précédent | Ctrl+Tab / Ctrl+Maj+Tab |
| Aller à l’onglet 1 à 8 | Ctrl+Alt+1 à 8 |
| Fractionner à droite / vers le bas | Alt+Maj++ / Alt+Maj+- |
| Déplacer le focus entre les volets | Alt+Flèche |
| Redimensionner le volet | Alt+Maj+Flèche |
| Agrandir / restaurer le volet | Ctrl+Maj+Z |
| Panneau de fichiers | Ctrl+Maj+E |
| Copier / coller | Ctrl+Maj+C / Ctrl+Maj+V |
| Rechercher | Ctrl+Maj+F |
| Exécuter une macro | Ctrl+Maj+M |
| Commande précédente / suivante (intégration du shell) | Ctrl+Haut / Ctrl+Bas |
| Historique des commandes | Ctrl+Maj+R |
| Zoom avant / arrière / réinitialiser | Ctrl++ / Ctrl+- / Ctrl+0 |
| Défiler d’une page vers le haut / le bas | Ctrl+Maj+Pg préc. / Pg suiv. |
| Plein écran | F11 |
| Paramètres | Ctrl+, |

Dans la barre latérale : Entrée ouvre, Maj+Entrée ouvre dans un volet fractionné, F2 modifie, Suppr supprime, Alt+Haut/Bas déplace. Dans un onglet RDP,
Ctrl+Alt+Origine rend le clavier à Rift.

## Modèle de sécurité

- **Les secrets ne touchent jamais le disque ni les journaux.** Les mots de passe, phrases secrètes de clés et clés privées importées vivent dans le
  Gestionnaire d’informations d’identification de Windows (DPAPI, lié à votre utilisateur Windows). Les fichiers de configuration ne contiennent aucun secret, donc
  une configuration divulguée n’expose que des noms d’hôte. Les fichiers de configuration sont écrits de façon atomique.
- **Les clés d’hôte sont vérifiées strictement** par rapport à `%USERPROFILE%\.ssh\known_hosts` (partagé avec OpenSSH,
  y compris les entrées hachées, `@revoked` et `[host]:port`). Les hôtes inconnus affichent l’empreinte et demandent
  avant d’être approuvés. Une clé modifiée (ou un type de clé modifié) ou une clé révoquée bloque la connexion
  avant l’authentification, affiche l’ancienne et la nouvelle empreinte et n’écrit rien. Il n’existe pas d’option
  « tout accepter ». Les certificats de serveur RDP sont vérifiés de la même façon ; les certificats FTPS peuvent être
  épinglés.
- **Verrou Windows Hello facultatif.** Les mots de passe et clés enregistrés exigent de nouveau Windows Hello (visage, empreinte digitale ou
  code PIN) après N minutes d’inactivité, un verrouillage de Windows ou une mise en veille. Désactivé par défaut. Il protège contre
  une personne devant votre PC déverrouillé, pas contre un logiciel malveillant exécuté sous votre compte.
- **Les fichiers de clé sur des chemins réseau sont refusés par défaut.** Ouvrir une clé sur un partage ou un lecteur réseau
  pourrait envoyer vos identifiants Windows à ce serveur ; un paramètre autorise les partages approuvés.
- **Les clés déverrouillées restent verrouillées par défaut.** « Mémoriser les clés déverrouillées » est facultatif ; une fois activé, les clés
  déchiffrées ne sont conservées qu’en mémoire, jusqu’à la fermeture de Rift, et sont abandonnées quand vous le désactivez.
- **Rien ne s’exécute tout seul à partir d’une importation.** Les profils partagés et les importations affichent les commandes de démarrage,
  redirections de ports, hôtes de rebond et transferts d’agent et les désactivent sauf si vous les autorisez ; le transfert
  d’agent n’est jamais activé par une importation.
- **Une configuration défectueuse n’est jamais écrasée en silence.** Un fichier modifié à la main ou tronqué est renommé en
  `*.bad-<timestamp>` et l’application démarre avec une bannière d’erreur.
- **Mises à jour signées.** Rift consulte les versions GitHub via HTTPS (désactivable). Chaque version fournit
  l’installateur plus un petit manifeste `rift-release <version> <sha256 of installer>` signé avec une clé
  ed25519 (`ssh-keygen -Y sign`, espace de noms `rift-release`). La clé publique est intégrée au
  binaire. Rift vérifie la signature et le hachage, exige une version strictement plus récente (pas de rétrogradation) et n’exécute
  rien dans le cas contraire. Vous pouvez vérifier vous-même un téléchargement avec `ssh-keygen -Y verify` ; la clé publique est
  `RELEASE_PUBKEY` dans `src/update.rs`.
  Avec « Installer les mises à jour automatiquement » (activé par défaut, uniquement tant que la recherche est activée), une nouvelle version est
  téléchargée et vérifiée en arrière-plan dans `%LOCALAPPDATA%\Rift\updates`, une notification propose
  « Redémarrer maintenant », et sinon elle s’installe silencieusement à la fermeture de Rift. Juste avant l’exécution de l’installateur,
  Rift verrouille le fichier et vérifie de nouveau la signature et le hachage, donc un fichier remplacé sur le disque ne s’exécute jamais.
  Avec le commutateur désactivé, une notification propose à la place l’installation en un clic. Rift redémarre tout seul après
  « Redémarrer maintenant » ou « Installer et redémarrer », jamais avec des droits d’administrateur.
- **L’intégration du shell ne saisit qu’un script fixe.** En mode Automatique, Rift envoie une ligne fixe issue du binaire
  (sans donnée utilisateur ni sortie de serveur interpolée) dans les sessions de terminal SSH uniquement (jamais SFTP,
  FTP ou RDP), seulement après que le shell de connexion s’est signalé comme bash, zsh ou fish, jamais quand une commande
  de démarrage est définie et jamais quand le shell envoie déjà des repères OSC 133. Ce que vous saisissez pendant ces
  premiers instants est conservé en mémoire (64 Kio au plus, jamais journalisé) et suit sans changement dès que le shell
  est prêt, donc il ne peut pas se mélanger au script. Si cela ne se passe pas bien, votre saisie part après quelques
  secondes sans configuration ; Ctrl+C saute l’attente. Une connexion qui demande un mot de passe ou autre chose
  ne reçoit aucun script. Si l’écran n’affiche aucune invite après une configuration échouée, seule la première ligne de votre
  saisie est envoyée, sans Entrée, et Rift le signale.
  Le shell d’un autre utilisateur (`sudo su -`, `sudo -i`, `su - utilisateur`) reçoit aussi le
  script, mais seulement sur une ligne vide qui ressemble à l’invite d’un shell, jamais à la demande
  du mot de passe. Ce que vous saisissez jusque-là, mot de passe compris, va directement au serveur
  et n’est ni retenu ni journalisé. Ce shell reçoit son propre nonce, qui n’est plus valable dès que
  vous le quittez, et parmi ces commandes seules celles de root entrent dans l’historique.
  Rien n’est écrit sur le serveur. Automatique est la valeur par défaut ; vous pouvez le désactiver sur la page d’accueil,
  dans les paramètres et par connexion. Les lignes de commande vues par ce biais sont conservées
  en mémoire pour le sélecteur d’historique et jamais journalisées. Le fragment porte un nonce aléatoire par session ;
  les lignes de commande et entrées d’historique signalées en ont besoin, donc la sortie du serveur ou un shell imbriqué ne peut pas
  glisser des commandes dans l’historique.
  (C’est pourquoi Bash avant 4.4 n’a pas d’historique.)
  Les entrées d’historique tiennent sur une seule ligne, sans caractères de contrôle ni caractères
  bidi invisibles, et sont insérées par collage entre crochets (bracketed paste). Les notifications Windows omettent la commande
  sauf si vous l’activez.
- La clé de signature des versions reste sur le PC du mainteneur, jamais dans le dépôt ni la CI.

## Confidentialité

Rift ne collecte rien et n’a pas de comptes. Hormis vos propres connexions, le seul accès réseau est
la recherche de mises à jour sur les versions GitHub, qui peut être désactivée dans les paramètres.

## Performances

Version release sur Windows 11, médianes :

| | |
|---|---|
| Démarrage à froid jusqu’à la première image, 500 connexions dans 20 dossiers | **~260 ms** (code propre à Rift : ~11 ms) |
| Connexion par clé avec 50 ms de latence jusqu’à ce que le shell soit prêt | **~435 ms** (OpenSSH pour Windows : ~540 ms) |
| Connexion par mot de passe avec 50 ms de latence | **~370 ms** |
| Hôte dont l’adresse IPv6 ne répond pas | **~265 ms** au lieu d’un délai de 2 s |
| Aller-retour d’écho, de la touche au tampon d’écran | **~66 µs**, les touches n’attendent jamais le terminal |
| Débit de sortie | **~100 Mio/s**, analysé hors du thread de l’interface, dessiné à l’image suivante |
| Inactif avec 5 sessions ouvertes | **~0,5 %** d’un cœur de CPU, **~25 Mo** de mémoire privée |
| Installateur | **9 Mio**, un seul exe, aucun runtime à installer |

Comment : rien de lent sur le chemin de démarrage, l’onglet s’ouvre au même clic que la connexion, happy
eyeballs (RFC 8305) pour IPv6/IPv4, requêtes de terminal et de shell envoyées ensemble, RSA sans attendre
la liste d’algorithmes du serveur, déchiffrement des clés hors des threads réseau, et le curseur ne
clignote que dans la fenêtre active.

Tous les chiffres et la façon de les reproduire : [docs/benchmarks.md](docs/benchmarks.md).

## Installation

Téléchargez `Rift-Setup-<version>.exe` depuis la page [Releases](https://github.com/MinecollYT/rift/releases)
et exécutez-le. Il s’installe par utilisateur dans `%LOCALAPPDATA%\Programs\Rift` sans droits d’administrateur (le
dossier peut être changé). La désinstallation conserve vos paramètres sauf si vous répondez Oui à la question « Supprimer aussi les paramètres, les connexions enregistrées, les mots de passe et les clés de Rift ? ».

Mode portable : un fichier `rift.portable` à côté de `rift.exe` garde la configuration à côté de l’exe.

L’installateur n’a pas encore de signature Authenticode, donc SmartScreen avertit au premier téléchargement. Vérifiez plutôt la
signature de la version, comme décrit dans [Modèle de sécurité](#modèle-de-sécurité).

Nécessite Windows 11 (x64).

## FAQ

<details>
<summary><b>Puis-je importer mes sessions depuis PuTTY, MobaXterm ou WinSCP ?</b></summary>

Oui : PuTTY, MobaXterm, WinSCP, XPipe et `~/.ssh/config` (le menu de profil de la barre latérale ou la palette
de commandes, « Importer depuis ... »). La page d’accueil le propose pour l’outil dont vous venez quand elle trouve
les sessions de cet outil. Un aperçu montre ce qui est importé et ce qui est ignoré ; les mots de passe ne sont pas repris.

</details>

<details>
<summary><b>Rift utilise-t-il mon <code>known_hosts</code> et mes clés existants ?</b></summary>

Oui. Les clés d’hôte sont lues dans `%USERPROFILE%\.ssh\known_hosts` et y sont écrites, le même fichier qu’OpenSSH
utilise. Les fichiers de clé sont utilisés sur place (seul le chemin est enregistré), et l’agent OpenSSH de Windows et Pageant
fonctionnent comme identités.

</details>

<details>
<summary><b>Où est ma configuration, et puis-je la synchroniser ?</b></summary>

`%APPDATA%\Rift` par défaut, ou n’importe quel dossier choisi dans Paramètres > Stockage, ou à côté de l’exe en mode
portable. Les fichiers ne contiennent aucun secret, donc un dossier synchronisé convient ; les secrets restent dans le Gestionnaire
d’informations d’identification de chaque PC.

</details>

<details>
<summary><b>Puis-je utiliser Rift au travail ?</b></summary>

Voir [Licence](#licence). Rift est réservé aux particuliers. L’utilisation au travail ou en entreprise nécessite un
accord écrit distinct avec l’auteur.

</details>

## État et limites connues

Rift est jeune. Couvert par des tests automatisés : gestion de la configuration, logique des clés d’hôte, client SSH contre un
serveur en processus, SFTP et FTP/FTPS contre des serveurs de test locaux, émulation de terminal et blocs de commande,
importations, partage de profil, vérification des mises à jour signées. Des tests d’intégration facultatifs exécutent les chemins SSH,
SFTP, FTP/FTPS, RDP, clés et importation contre de vrais OpenSSH, vsftpd, xrdp et puttygen dans Docker,
et l’intégration du shell dans de vrais bash, zsh et fish. Chaque vue a été vérifiée lors de trois
séries d’audit par captures d’écran (anglais et allemand, clair et sombre).

Limites :

- Windows 11 x64 uniquement. Pas de signature Authenticode (avertissement SmartScreen).
- La plupart des fonctionnalités ajoutées le 13/12/2026 (palette, connexion rapide, fenêtres, shells locaux, panneau de fichiers, onglets
  SFTP, gestionnaire de clés, outils, journalisation, surlignage, transfert d’agent, Windows Hello, RDP, ancrage,
  intégration du shell), l’ordre par glisser-déposer de la barre latérale et Annuler pour la suppression (14/12/2026) ont
  des tests automatisés pour leur logique mais n’ont pas encore été testés à la main sur de vrais serveurs.
- RDP : pas encore testé à la main sur un hôte Windows avec NLA. Pas d’audio, de redirection de lecteurs, de passerelle
  RD ni de Kerberos ; presse-papiers texte uniquement. Avec xrdp (sans NLA), un mot de passe incorrect aboutit à
  l’écran de connexion propre à xrdp, donc Rift ne peut pas l’afficher comme une erreur d’authentification (avec Windows et NLA, si).
- Intégration du shell : le repère d’une commande est abandonné quand le rétrécissement de la fenêtre coupe la cellule marquée.
  bash ne signale pas lui-même la ligne de commande, donc Rift la lit à l’écran ; avec une mauvaise locale
  sur le serveur, une ligne repliée peut sortir tronquée.
- Panneau de fichiers : pas encore d’envoi ni de téléchargement de dossiers.
- Les fractionnements et onglets vers le même serveur ouvrent chacun leur propre connexion SSH.
- Importation depuis Royal TS et mRemoteNG : pas encore (ils nécessitent des fichiers d’exportation). Pas de synchronisation cloud (voulu).
- `cargo audit` ne signale aucune vulnérabilité. Il avertit uniquement pour des crates transitives : non maintenues
  `atomic-polyfill`, `instant`, `paste`, `pin-utils`, `rustls-pemfile`, `ttf-parser`, `zbus_names`,
  `zvariant`, `zvariant_derive` (surtout via GPUI), et des avis d’unsoundness pour `heapless` 0.7 (via
  la prise en charge des cartes à puce d’IronRDP).

## Compiler depuis les sources

Il vous faut Windows 11, la chaîne d’outils Rust stable (rustup la choisit d’après `rust-toolchain.toml`) et les
MSVC Build Tools avec un SDK Windows. Compiler pour votre usage personnel est autorisé. Distribuer des builds
ou des versions modifiées ne l’est pas (voir [Licence](#licence)).

```
cargo build --release
cargo test
```

Serveurs de test pour essayer :

- `cargo run --example echo_server` démarre un serveur de test SSH local sur le port 2222 (mot de passe `test`).
- `cargo run --example demo_server` est le serveur derrière les captures d’écran : il écoute sur 127.0.0.2
  à 127.0.0.5 port 22, accepte n’importe quel utilisateur avec le mot de passe `test` ou n’importe quelle clé, répond à quelques commandes
  (`fastfetch`, `htop`, `df -h`, `git pull`, ...) avec des repères d’intégration du shell, alimente les widgets de
  serveur et sert une petite racine web factice via SFTP.
- `scripts/audit-tour.ps1 -Out <folder> -Readme` reconstruit les captures d’écran du README avec un profil de démonstration
  dans une configuration portable isolée (fonctionnalité `audit-tour` réservée au développement, jamais dans les builds release). Avec
  `-Lang de`, il prend les images allemandes pour `docs/screenshots/de/`. Sans
  `-Readme`, il capture chaque vue pour un contrôle visuel.
- `scripts/docker-tests.ps1` exécute les tests d’intégration contre de vrais OpenSSH, vsftpd, xrdp et
  puttygen dans Docker (facultatif, nécessite Docker, environ 1 min ; supprime ensuite ses conteneurs).

## Crédits

Construit avec [GPUI](https://www.gpui.rs/), [gpui-component](https://github.com/longbridge/gpui-kit),
[russh](https://github.com/warp-tech/russh), [alacritty_terminal](https://github.com/alacritty/alacritty),
[IronRDP](https://github.com/Devolutions/IronRDP) et de nombreuses autres crates open source. Licences et
sources : [THIRD_PARTY.md](THIRD_PARTY.md) ; l’installateur ajoute chaque texte de licence sous le nom
`THIRD_PARTY_LICENSES.txt` ; Paramètres > À propos ouvre les fichiers de licence. Rift ne copie aucun code de projets GPL ou AGPL. L’apparence s’inspire d’
[Arke](https://github.com/Koimsurai/Arke) et a été reconstruite de zéro.

## Licence

[PolyForm Strict 1.0.0](LICENSE) : usage personnel uniquement. Vous ne pouvez ni modifier ni redistribuer le code ou
le programme. Tous les autres droits sont réservés. L’usage commercial n’est possible que par accord écrit distinct ;
contactez l’auteur via [GitHub](https://github.com/MinecollYT).

## Avertissement sur l’IA

Rift est fait avec Claude mais testé par un humain normal :)
