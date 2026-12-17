<p align="center"><img src="docs/icons/final/rift.svg" width="96" alt="Logotipo do Rift"></p>

<h1 align="center">Rift</h1>

<p align="center"><b>Um gerenciador de conexões nativo para Windows 11: SSH, SFTP, FTP/FTPS, RDP e shells locais.</b><br>
Renderizado pela GPU, escrito em Rust. Um único exe pequeno, sem Electron, sem nuvem.</p>

<p align="center">
  <a href="https://github.com/MinecollYT/rift/releases"><img src="https://img.shields.io/github/v/release/MinecollYT/rift?label=release&color=7c3aed" alt="Versão mais recente"></a>
  <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-7c3aed" alt="Windows 11 x64">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-PolyForm%20Strict%201.0.0-7c3aed" alt="Licença: PolyForm Strict 1.0.0"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <b>Português (Brasil)</b> · <a href="README.ru.md">Русский</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/hero-light.png">
  <img src="docs/screenshots/hero.png" alt="Janela principal do Rift: pastas de conexões na barra lateral com widgets de servidor abaixo, três guias, a ativa dividida em um terminal SSH exibindo fastfetch e o painel de arquivos SFTP do mesmo servidor">
</picture>

<div align="center">

### Download

**[Rift-Setup.exe da versão mais recente](https://github.com/MinecollYT/rift/releases/latest)** · Windows 11 x64 · instalação por usuário, sem direitos de administrador

</div>

<table align="center">
  <tr>
    <td align="center" width="25%"><h3>~260 ms</h3>da inicialização a frio ao primeiro quadro<br><sub>com 500 conexões em 20 pastas</sub></td>
    <td align="center" width="25%"><h3>~435 ms</h3>logon com chave a 50 ms de latência<br><sub>OpenSSH para Windows: ~540 ms</sub></td>
    <td align="center" width="25%"><h3>0</h3>segredos em arquivos de configuração<br><sub>somente o Gerenciador de Credenciais do Windows</sub></td>
    <td align="center" width="25%"><h3>0</h3>telemetria, contas<br>ou nuvem<br><sub>somente uma verificação de atualização, que pode ser desativada</sub></td>
  </tr>
</table>

## Por que o Rift

- **Uma janela para todo jeito de entrar em uma máquina.** Terminais SSH, painéis de arquivos SFTP e FTP,
  áreas de trabalho RDP, shells locais e pequenas ferramentas de rede, lado a lado em guias e divisões.
- **É rápido, e dá para medir.** Cerca de 260 ms até o primeiro quadro com 500 conexões e um logon com
  chave cerca de 100 ms mais rápido que o OpenSSH a 50 ms de latência. Veja [Desempenho](#desempenho).
- **Guarda os segredos onde o Windows os guarda.** Senhas, frases secretas e chaves importadas ficam no
  Gerenciador de Credenciais do Windows. A configuração contém nomes de host, não credenciais.
- **É rigoroso com as chaves de host.** Chaves desconhecidas são mostradas antes de você confiar nelas e
  chaves alteradas bloqueiam a conexão. Não existe opção para desativar isso.
- **Combina com as ferramentas que você já conhece.** Importe de `~/.ssh/config`, PuTTY, MobaXterm, WinSCP e
  XPipe, e comece com uma predefinição de atalhos do Windows Terminal, MobaXterm, Royal TS, PuTTY ou tmux.

## Recursos

<table>
  <tr>
    <td width="50%" valign="top"><a href="docs/animations/connect-hostkey.gif"><img src="docs/screenshots/connect.png" alt="Abrindo web-01: a caixa de diálogo de chave de host desconhecida mostra a impressão digital SHA256 de 127.0.0.2:22 com Cancelar e Confiar e conectar"></a><br><b>Conectar</b><br>A guia abre no mesmo clique; uma chave de host desconhecida mostra primeiro a impressão digital. <a href="docs/animations/connect-hostkey.gif">Veja a animação</a>.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/connection-editor.png" alt="Editor de conexão de web-02: protocolo SSH com uma dica curta, host, porta, identidade salva, pasta, cor da etiqueta e ícone, host de salto bastion e um encaminhamento de porta local 8080 para 127.0.0.1:80"><br><b>Editor de conexão</b><br>SSH, SFTP, FTP, FTPS e RDP, com hosts de salto e encaminhamentos de porta.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-gutter.png" alt="Terminal com uma barra colorida à esquerda de cada comando: verde para ls, git pull, uptime e df, vermelha para cat /etc/shadow, que falhou com Permission denied"><br><b>Blocos de comando</b><br>Barra verde para êxito, vermelha para um comando com falha; código de saída e duração ao passar o mouse.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-sticky.png" alt="Ao rolar pela saída longa do journalctl, a linha de comando permanece fixa no topo com Saída 0 à direita"><br><b>Cabeçalho de comando fixo</b><br>O comando permanece no topo enquanto você rola pela saída dele.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/shell-history.png" alt="Seletor do histórico de comandos sobre o terminal, listando journalctl -u nginx -n 80, df -h, uptime, cat /etc/shadow, git pull e ls -la, com a dica Enter: inserir no prompt, Shift+Enter: executar"><br><b>Histórico de comandos</b><br>Ctrl+Shift+R lista comandos anteriores; Enter insere, Shift+Enter executa.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/file-permissions-light.png" alt="Tema claro: guia SFTP da conexão shop files em /var/www/shop com as colunas tamanho, modificado, permissões, proprietário e grupo, e a caixa de diálogo de permissões de deploy.sh com octal 750, caixas de leitura, gravação e execução e listas suspensas de proprietário e grupo"><br><b>Painel de arquivos</b><br>SFTP, FTP e FTPS ao lado do terminal ou em uma guia própria.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/rdp.png" alt="Guia RDP de office-pc pedindo nome de usuário e senha, com Cancelar e Conectar"><br><b>Área de trabalho remota</b><br>Cliente RDP próprio do Rift; o certificado do servidor é verificado como uma chave de host.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/docking.png" alt="O painel de terminal web-01 sendo arrastado sobre o painel de arquivos; a metade direita do painel de destino está destacada como zona de soltura"><br><b>Encaixe</b><br>Solte guias e painéis em qualquer lado de um painel, ou em uma janela própria.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/key-manager.png" alt="Configurações > Identidades: a identidade deploy key e a lista de chaves SSH com uma chave expandida: tipo, comentário, impressões digitais SHA256 e MD5, arquivo, randomart e botões para copiar, salvar como RFC 4716 ou PuTTY, alterar frase secreta ou comentário, adicionar ao agente e copiar para o servidor"><br><b>Gerenciador de chaves</b><br>Cada chave com impressões digitais e randomart; gere, converta e copie para um servidor.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/macro-confirm.png" alt="Caixa de diálogo de confirmação Executar “Restart nginx”? digitada em web-01 e web-02, mostrando as duas linhas com um símbolo de Enter no fim de cada uma, Cancelar e Executar"><br><b>Macros</b><br>Comandos salvos para uma ou várias sessões, mostrados exatamente como são antes de executar.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/settings-widgets.png" alt="Configurações > Widgets: CPU 2 s, RAM 10 s, Discos 1 min, Carga 10 s, Rede 2 s, Tempo ativo 1 min e Sistema 5 min, cada um com um local (barra lateral ou barra de status), uma chave seletora de ativar/desativar e setas para reordenar"><br><b>Widgets de servidor</b><br>CPU, RAM, discos, rede e mais, lidos pela conexão SSH aberta.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/import-preview.png" alt="Pré-visualização da importação do MobaXterm: quatro sessões (SSH, RDP, FTP e uma em Work / Lab) serão importadas, uma sessão VNC é ignorada porque o Rift não tem VNC; as senhas salvas não são importadas"><br><b>Importação</b><br>De ssh config, PuTTY, MobaXterm, WinSCP e XPipe, com pré-visualização.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/command-palette.png" alt="Paleta de comandos sobre a janela principal listando entradas Conectar para cada conexão salva com seus hosts e entradas Conectar dividindo à direita"><br><b>Paleta de comandos</b><br>Pesquisa aproximada em conexões, macros, ações de guia e configurações.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/welcome.png" alt="Página de boas-vindas, exibição Personalizar: de onde você está vindo (Windows Terminal), importar conexões de ~/.ssh/config, idioma, tema, cor de destaque, fonte do terminal e tamanho da fonte com uma pré-visualização ao vivo"><br><b>Página de boas-vindas</b><br>Escolha a ferramenta de onde você vem e o Rift ajusta os atalhos e o copiar e colar dela.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-port-check.png" alt="Guia Ferramentas, verificação de portas de 127.0.0.2 para 22, 80, 443, 3306, 5432 e 8080: 22 aberta (ssh), as outras fechadas"><br><b>Verificação de portas</b><br>Listas e intervalos, aberta, fechada e filtrada com nomes de serviços.</td>
    <td width="50%" valign="top"><img src="docs/screenshots/tools-passphrase.png" alt="Gerador de senhas no modo frase secreta: seis palavras com inicial maiúscula e um dígito, cerca de 68 bits de entropia"><br><b>Gerador de senhas e frases secretas</b><br>A área de transferência é limpa novamente após 30 s (configurável).</td>
  </tr>
</table>

- **Conexões**: SSH, SFTP, FTP, FTPS e RDP em pastas com cores de etiqueta e ícones, ordenadas por nome
  ou por arrastar e soltar, hosts de salto encadeados, encaminhamentos de porta locais, remotos e SOCKS5.
- **Terminal**: guias e divisões, truecolor, pesquisa no scrollback, regras de realce, registros de sessão e
  shells locais (PowerShell, cmd, WSL).
- **Integração com o shell**: blocos de comando via OSC 133, salto entre prompts, uma notificação quando um
  comando longo termina.
- **Arquivos**: painéis SFTP, FTP e FTPS com fila de transferências, envios seguros, permissões, edição no
  seu próprio editor, seguir a pasta do shell.
- **Área de trabalho remota**: RDP com TLS e NLA, ajuste à guia, teclado completo, área de transferência de texto nos dois sentidos.
- **Encaixe e janelas**: qualquer conteúdo em qualquer painel, arraste para dividir ou juntar, janelas destacáveis.
- **Ferramentas**: verificação de portas, ping TCP e ICMP, consulta DNS, gerador de senhas e frases secretas.
- **Chaves e identidades**: logons reutilizáveis, um gerenciador de chaves no estilo do PuTTYgen, conversão de `.ppk`,
  `ssh-copy-id`, agente OpenSSH do Windows ou Pageant, encaminhamento de agente opcional.
- **Macros**: por conexão, por pasta ou globais, com marcadores e uma etapa de confirmação opcional.
- **Widgets de servidor**: estatísticas de servidores Linux na barra lateral ou na barra de status, nada para instalar no
  servidor.
- **Importação e compartilhamento**: de ssh config, PuTTY, MobaXterm, WinSCP e XPipe; exportação de perfil,
  opcionalmente criptografada.
- **Conexão rápida e atalhos**: `usuário@host` a partir de um campo ou da paleta, links `ssh://` opcionais, cinco
  predefinições de atalhos, todas as teclas reatribuíveis.
- **Aparência e configurações**: claro, escuro, cor de destaque, Mica, Acrílico ou uma imagem de plano de fundo, perfis,
  modo portátil, dez idiomas de interface.

[Todos os recursos em detalhe](#todos-os-recursos) · [Atalhos padrão](#atalhos-padrão) · [Modelo de segurança](#modelo-de-segurança)

## Todos os recursos

Clique em uma área para expandi-la.

<details>
<summary><b>Conexões e protocolos</b></summary>

- Tipos de conexão: **SSH** (terminal), **SFTP** (somente painel de arquivos), **FTP**, **FTPS** (explícito e
  implícito) e **RDP**. Os shells locais abrem pelo menu + (veja Terminal).
- Barra lateral com pastas e subpastas, cores de etiqueta (9 cores) e uma caixa de pesquisa que filtra
  conforme você digita e mantém o caminho da pasta de cada resultado.
- Ordene por nome ou na sua própria ordem: arraste conexões e pastas para cima, para baixo ou para dentro de uma pasta
  (Alt+Seta para cima/para baixo, "Mover para a pasta..." no menu de clique com o botão direito), com Desfazer na notificação. A ordem
  acompanha a exportação do perfil.
- Excluir uma conexão ou pasta mostra uma notificação com Desfazer: o item volta ao mesmo lugar
  com todas as suas configurações, uma pasta recupera o conteúdo, e as senhas e frases secretas salvas são mantidas
  até a notificação sumir.
- Ícones para conexões e pastas: cerca de 240 para escolher (símbolos Lucide mais logotipos de sistemas operacionais e serviços
  como Debian, Proxmox, Docker ou PostgreSQL), com pesquisa em inglês e no idioma da interface, coloridos com a
  cor da etiqueta. A barra lateral e as guias os mostram.
- Clique duplo ou Enter abre uma conexão em uma nova guia, Shift+Enter a abre em uma divisão ao lado do
  painel atual. "Abrir todas" em uma pasta abre cada conexão dela como guias.
- Menu de clique com o botão direito: abrir, abrir dividindo à direita ou abaixo, editar (F2), duplicar, excluir (Del), nova
  conexão, nova pasta, editar pasta (nome e ícone), alterar ícone. Excluir uma pasta sobe o
  conteúdo dela um nível, nenhuma conexão é perdida.
- Campos da conexão: nome, host, porta, credenciais, pasta, cor da etiqueta, ícone, observação, comando de inicialização
  (executado após o logon), intervalo de keepalive, host de salto, encaminhamentos de porta, encaminhamento de agente e modo de
  integração com o shell. O editor mostra uma dica curta por protocolo e apenas os campos que esse protocolo usa.
- Hosts de salto (ProxyJump), também encadeados. Cada salto verifica a própria chave de host e entra com a própria
  identidade. Um host de salto excluído ou com defeito mostra um ícone de aviso com o motivo.
- Encaminhamento de portas por conexão: local (`-L`), remoto (`-R`) e SOCKS5 dinâmico (`-D`).
- A guia abre no mesmo clique e mostra "Conectando a ..." até o shell estar pronto. Uma sessão com falha
  ou interrompida mostra o motivo com Reconectar, Fechar e Editar conexão.
- Indicadores de acessibilidade opcionais na barra lateral (Configurações > Conexões > Ferramentas).

</details>

<details>
<summary><b>Terminal</b></summary>

- Guias e painéis divididos em qualquer layout (dividir à direita, dividir abaixo), mova o foco e redimensione os painéis com o
  teclado, duplique uma guia, vá para as guias de 1 a 8.
- 256 cores e truecolor, texto largo e não ASCII (trema, CJK, emoji), programas em tela cheia como
  vim e htop, scrollback, zoom por painel, tela inteira (F11).
- Pesquisa na saída e no scrollback (Ctrl+Shift+F): diferenciar maiúsculas e minúsculas, expressões regulares, contagem de ocorrências, todas as
  ocorrências realçadas.
- Copiar e colar no estilo do Windows Terminal (selecionar, Ctrl+Shift+C / V, Ctrl+C sem seleção é
  SIGINT, menu de clique com o botão direito) ou no estilo do PuTTY (selecionar copia, botão direito cola).
- Família e tamanho da fonte e altura da linha, estilo do cursor (barra, bloco, sublinhado) e piscar, tamanho do
  scrollback, sinal sonoro (desativado, piscar, som).
- Regras de realce: palavras ou expressões regulares em uma cor à sua escolha (predefinições de erro, aviso e ok).
  Somente na exibição, copiar e pesquisar veem o texto simples.
- Registros de sessão como no PuTTY: por conexão ou para todas as sessões, iniciar e parar pelo menu de clique com o
  botão direito da guia, texto simples (cores removidas) ou bruto. Os prompts de logon do próprio Rift nunca chegam ao
  registro, mas a entrada ecoada chega. Uma guia em registro mostra um ponto vermelho pulsante (estático com as animações do Windows
  desativadas; também no cabeçalho do painel em uma divisão), e a dica de ferramenta mostra o nome do arquivo.
- Guias de shell local: PowerShell 7, Windows PowerShell, cmd, toda distribuição WSL e seus próprios perfis
  (programa, argumentos, pasta inicial, ambiente). Ctrl+Shift+L abre o padrão; divisões,
  pesquisa, realce e copiar/colar funcionam como nas guias SSH.

</details>

<details>
<summary><b>Integração com o shell</b></summary>

A integração com o shell usa o OSC 133, as mesmas marcas que o VS Code, o Windows Terminal e o iTerm2 usam, e transforma
a saída em blocos de comando:

- Uma barra colorida à esquerda de cada comando (verde para êxito, vermelha para erro), código de saída e duração ao passar o mouse, um clique
  na barra seleciona a saída.
- O comando permanece fixo no topo enquanto você rola pela saída longa dele; um clique salta até ele.
- Ctrl+Seta para cima / Ctrl+Seta para baixo salta entre prompts. Copie um comando ou a saída dele pelo menu de clique com o botão direito,
  pela paleta ou por uma tecla.
- Seletor do histórico de comandos (Ctrl+Shift+R): Enter insere, Shift+Enter executa. Mantido somente na memória.
- Correções para comandos com falha: depois de `gti status`, um pequeno `git status` aparece ao lado do cursor.
  Tab ou um clique o insere, Esc ou continuar digitando o oculta; ele nunca é executado sozinho. Calculado no seu
  PC a partir de regras embutidas (inspirado no [thefuck](https://github.com/nvbn/thefuck)), pode ser desativado.<br>
  <img src="docs/screenshots/command-fix.png" alt="Terminal de build-01: gti pull falhou com command not found e tem uma barra vermelha; ao lado do cursor do novo prompt, uma pequena caixa oferece git pull com uma dica da tecla Tab" width="720">
- Uma notificação quando um comando longo (padrão 10 s) termina enquanto a guia dele não está visível; um clique
  coloca o painel em foco.
- Configuração, global e por conexão: Automática (padrão; o Rift envia um pequeno script de uma linha para a
  sessão após o logon para bash, zsh e fish; nada é gravado no servidor, e isso também ativa
  o seguir pasta), Desativada ou Manual (linhas para copiar em `.bashrc`, `.zshrc`, `config.fish`). Shells que
  já enviam as marcas (starship, configuração do VS Code) não precisam de nada. As guias locais do PowerShell também a têm,
  com uma chave seletora própria; o cmd não tem suporte.
  Automática também cobre o shell de outro usuário que você abre ali com `sudo su -`, `sudo -i` ou
  `su - usuário`.
  O bash anterior ao 4.4 não informa quando um comando começa; por isso, nesse shell não há
  histórico de comandos, correções nem configuração após uma troca de usuário.

</details>

<details>
<summary><b>Arquivos: SFTP, FTP e FTPS</b></summary>

- Painel de arquivos para guias SSH (Ctrl+Shift+E): SFTP pelo mesmo logon, ao lado do terminal.
- Conexões SFTP como guias somente de arquivos: o logon SSH completo (chaves, agente, hosts de salto, verificação de chave de host),
  sem terminal. Conexão rápida com `sftp://`.
- FTPS (explícito e implícito) e FTP simples como guias somente de arquivos. O FTP simples avisa primeiro (sempre, uma vez
  por inicialização ou nunca, além de "Não perguntar novamente para esta conexão"). Os certificados FTPS podem ser fixados
  (modo flexível ou estrito).
- Navegar, ordenar, renomear, excluir, nova pasta, enviar por arrastar e soltar, baixar, fila de transferências com
  progresso e cancelamento. Os envios vão primeiro para um arquivo `.rift-part`, então um envio com falha nunca destrói
  o arquivo antigo.
- Caixa de diálogo de permissões (octal ou caixas de seleção, setuid/setgid/sticky, também recursiva para pastas) com
  proprietário e grupo (SFTP), além das colunas de proprietário, grupo e permissões. O FTP usa `SITE CHMOD`. Uma
  alteração recursiva nunca segue um link que tenha sido trocado nesse meio-tempo.
- Barra de ferramentas com as ações comuns; em um painel estreito, elas vão para o menu “Mais ações”.
- Abra um arquivo remoto no seu editor: o Rift o envia novamente ao salvar e pergunta antes se a cópia do servidor
  mudou. Somente tipos de texto simples vão para o aplicativo padrão, todo o resto abre no Bloco de Notas.
- Seguir pasta: o painel segue a pasta atual do shell (OSC 7, alternância na barra de ferramentas; o Rift
  mostra a linha para adicionar ao seu shell ou configura isso com a integração com o shell em Automática).

</details>

<details>
<summary><b>Área de trabalho remota (RDP)</b></summary>

- As conexões RDP abrem como guias, com o cliente próprio do Rift (IronRDP): TLS e NLA/CredSSP, usuário, senha
  e domínio de identidades ou de credenciais próprias, ajuste à guia (a área de trabalho remota segue o tamanho da
  guia) ou um tamanho fixo.
- O certificado do servidor é verificado como uma chave de host SSH: um desconhecido pergunta com a impressão digital dele, um
  alterado bloqueia.
- O teclado (inclusive a tecla Windows e Alt Gr) e o mouse vão para a área de trabalho remota enquanto ela tem foco;
  Ctrl+Alt+Home devolve o teclado ao Rift, Ctrl+Alt+Del é um botão. Área de transferência de texto nos dois sentidos.

</details>

<details>
<summary><b>Encaixe e janelas</b></summary>

- Qualquer conteúdo em qualquer painel: terminais SSH e locais, áreas de trabalho RDP, painéis de arquivos SFTP/FTP, as ferramentas
  e as configurações, cada um em seu próprio painel com seu próprio título. Abra qualquer um deles em uma divisão (menu da barra lateral,
  paleta, a lista suspensa +).
- Arraste uma guia, ou um painel pelo cabeçalho, sobre um painel e solte em um lado (dividir ali) ou no meio
  (ao lado dele). Solte um painel na barra de guias para ter uma guia própria, em outra guia para juntá-lo. Arraste os divisores
  para redimensionar (clique duplo: 50/50), maximize um painel dentro da guia (Ctrl+Shift+Z), troque painéis pela
  paleta. As sessões continuam em execução enquanto se movem.
- Janelas destacáveis: arraste uma guia ou um painel para fora da janela para uma janela própria, ou para outra janela do
  Rift (também nos menus de clique com o botão direito e na paleta). Terminais e RDP se movem entre janelas;
  painéis de arquivos, ferramentas e configurações ficam na janela deles.

</details>

<details>
<summary><b>Ferramentas</b></summary>

- Guia Ferramentas: verificação de portas (listas e intervalos, com um aviso para verificar somente os seus próprios hosts), ping
  TCP e ICMP, consulta DNS, gerador de senhas e gerador de frases secretas (lista de palavras da EFF).
- As senhas copiadas são removidas da área de transferência após um tempo definido (padrão 30 s, 0 = nunca).

</details>

<details>
<summary><b>Chaves e identidades</b></summary>

- Uma identidade é um logon reutilizável: um nome de usuário mais senha, chave privada ou agente SSH. As conexões
  escolhem uma, ou usam o próprio nome de usuário e método de logon. Um nome de usuário vazio é solicitado ao conectar.
- Senhas: salvas no Gerenciador de Credenciais do Windows ou solicitadas a cada conexão.
- Chaves: importe um arquivo, cole uma chave (OpenSSH ou PEM), gere uma, ou aponte para um arquivo de chave no disco
  (somente o caminho é armazenado). Frase secreta salva opcional. Copie a chave pública com um clique.
- Gerenciador de chaves como o PuTTYgen (Configurações > Identidades): cada chave em `~/.ssh`, nas identidades e no
  agente, com tipo, bits, impressões digitais SHA256/MD5 e randomart. Gere chaves Ed25519, ECDSA ou RSA,
  altere a frase secreta ou o comentário, adicione ao agente, crie uma identidade.
- Converter: `.ppk` do PuTTY (v2, v3) para OpenSSH e vice-versa, PEM/PKCS#8 para OpenSSH, chave pública como OpenSSH
  ou RFC 4716. A importação do PuTTY converte chaves `.ppk` sob demanda.
- Copie uma chave pública para um servidor (como `ssh-copy-id`) por uma guia aberta, sem duplicatas.
- Agente SSH: agente OpenSSH do Windows ou Pageant, opcionalmente limitado a uma chave pública.
- Encaminhamento de agente (`ssh -A`): por conexão, desativado por padrão, somente para o destino (nunca para hosts de
  salto). O root desse servidor pode usar suas chaves enquanto você está conectado; o editor avisa. As importações de perfil
  e de ssh config nunca o ativam.
- "Lembrar chaves desbloqueadas" opcional: uma chave desbloqueada uma vez permanece descriptografada na memória até o Rift fechar,
  então as conexões seguintes pulam o prompt da frase secreta. Desativado por padrão, nunca gravado em disco.

</details>

<details>
<summary><b>Macros</b></summary>

- Comandos salvos por conexão, por pasta ou globais, digitados na sessão pela barra de guias, pelo menu de clique com o
  botão direito, pela paleta, por Ctrl+Shift+M ou por um atalho próprio.
- Marcadores (`{host}`, `{user}`, `{input:...}`), opcionalmente enviados para várias sessões de uma vez.
- "Perguntar antes de executar" por macro: mostra o texto exato que será digitado, com Enter, espaços no final
  e caracteres ocultos tornados visíveis, e as sessões de destino, e espera por Executar. Macros com
  caracteres de controle sempre perguntam.

</details>

<details>
<summary><b>Widgets de servidor</b></summary>

- CPU com histórico, RAM e swap, carga, discos, rede, tempo ativo e SO do servidor da guia ativa,
  além de seus próprios widgets de comando, na barra lateral ou em uma barra de status.
- Lidos pela conexão SSH aberta, nada para instalar no servidor. Somente servidores Linux.
- Cada widget integrado tem seu próprio intervalo de atualização (de 1 s a 5 min); os valores vencidos compartilham um comando por
  ciclo. Somente o servidor da guia ativa é consultado, e apenas enquanto o Rift não está minimizado.

</details>

<details>
<summary><b>Importação e compartilhamento</b></summary>

- Importe de `~/.ssh/config` (com Include, padrões de Host, ProxyJump, e LocalForward /
  RemoteForward / DynamicForward como encaminhamentos de porta quando marcados na pré-visualização) e de sessões
  do PuTTY, com uma pré-visualização do que é importado e do que é ignorado e por quê.
- Importe direto do MobaXterm, WinSCP e XPipe instalados (sem arquivo de exportação): sessões SSH, SFTP, RDP, FTP
  e FTPS com suas pastas, arquivos de chave e hosts de salto (gateways, túneis). As senhas nunca
  são lidas; o Rift pergunta na primeira conexão. As entradas de menu só aparecem quando os dados do
  aplicativo são encontrados.
- Exportação de perfil para um arquivo para compartilhá-lo, opcionalmente criptografado com uma senha (Argon2id +
  XChaCha20-Poly1305) e opcionalmente com os segredos salvos. A importação mostra o que seria executado sozinho
  (comandos de inicialização, encaminhamentos de porta, hosts de salto, encaminhamento de agente) e o desativa, a menos que você
  permita.

</details>

<details>
<summary><b>Conexão rápida, links, paleta de comandos, atalhos</b></summary>

- Paleta de comandos (Ctrl+Shift+P em todas as predefinições): pesquisa aproximada em conexões, macros, ações de guia e painel,
  páginas de configurações, importação/exportação, tema e idioma. Digitar `usuário@host` oferece conectar.
- Conexão rápida: digite `usuário@host:porta` no campo acima da pesquisa da barra lateral (Ctrl+Shift+N) e
  pressione Enter. Mesma verificação de chave de host e mesmos prompts das conexões salvas; a guia oferece "Salvar como
  conexão". Os últimos 10 destinos são mantidos (sem segredos).
- Links `ssh://`: opcionais, desativados por padrão (Configurações > Conexões). Um link nunca conecta por
  conta própria, ele pergunta primeiro e oferece uma conexão salva correspondente. Um Rift em execução recebe o link.
- Predefinições de atalhos: Windows Terminal (padrão), MobaXterm, Royal TS, PuTTY e tmux (prefixo Ctrl+B,
  sequências como `ctrl-b c`). O que cada predefinição define e de onde vêm os valores:
  [docs/presets.md](docs/presets.md).
- Todo atalho pode ser alterado ou removido; suas alterações têm prioridade sobre a predefinição. Os conflitos são
  mostrados, e as teclas alteradas podem ser redefinidas uma a uma.
- Os atalhos (ações e macros) são digitados (`ctrl-alt-d`) ou gravados com o
  botão de teclado ao lado do campo: pressione as teclas, e uma segunda tecla em até um segundo forma uma sequência.
  Atalhos Ctrl+Alt que digitam um caractere no seu layout (Alt Gr, por exemplo `ctrl-alt-q` é `@` em teclados
  alemães) recebem um aviso, pois o caractere tem prioridade no terminal.

<img src="docs/animations/keymap.gif" width="100%" alt="Configurações > Teclado: a predefinição de atalhos trocada de Windows Terminal para MobaXterm e depois para tmux, as teclas abaixo mudam">

</details>

<details>
<summary><b>Aparência, perfis e configurações</b></summary>

- Claro, escuro ou seguir o Windows. Cor de destaque: roxo do Rift ou a sua própria.
- Plano de fundo da janela: Mica, Acrílico, Sólido ou uma imagem à sua escolha (PNG, JPEG, WebP) com controles deslizantes de desfoque e
  escurecimento. O Rift guarda uma cópia da imagem na pasta de configuração dele.
- Menus e pop-ups no estilo do Windows 11 com navegação pelo teclado e dicas de atalhos. Os números seguem o
  idioma da interface (`1,5` em alemão, `1.5` em inglês).
- Perfis: conjuntos separados de pastas, identidades e conexões, por exemplo trabalho e casa. Troque
  pela barra lateral; crie, renomeie, duplique e exclua em Configurações > Perfis.
- Páginas de configurações: Aparência, Terminal, Shells locais, Conexões, Widgets, Identidades, Teclado,
  Macros, Perfis, Armazenamento, Atualizações, Sobre. Uma caixa de pesquisa encontra qualquer configuração, e cada página pode ser
  redefinida com um clique.
- Padrões para novas conexões (porta, usuário, keepalive), tempo limite de conexão, confirmação de fechamento com sessões
  abertas.
- Pasta de configuração: `%APPDATA%\Rift`, qualquer pasta que você escolher (o Rift move os arquivos) ou o modo portátil.
- **Dez idiomas**: inglês, alemão, espanhol, francês, português (Brasil), russo, chinês (simplificado e tradicional), japonês e coreano, seguindo o idioma de exibição do Windows ou definido manualmente. Todos, exceto inglês e alemão, são traduções feitas por IA que ainda não foram revisadas por um falante nativo.

<img src="docs/animations/background.gif" width="100%" alt="Configurações: plano de fundo da janela trocado de Sólido para Imagem, controles deslizantes de desfoque e escurecimento movidos e, em seguida, o terminal no novo plano de fundo">

</details>

<details>
<summary><b>Página de boas-vindas</b></summary>

- Na primeira inicialização: escolha a ferramenta de onde você vem (Windows Terminal / OpenSSH, MobaXterm, Royal TS, PuTTY,
  XPipe, tmux) e o Rift ajusta atalhos, copiar e colar, cursor e sinal sonoro de acordo, e oferece
  importar as conexões dela.
- Personalize idioma, tema, cor de destaque, fonte e tamanho com uma pré-visualização ao vivo, marque chaves existentes em
  `%USERPROFILE%\.ssh` e no agente SSH em execução para transformá-las em identidades, escolha a pasta de
  configuração.
- Pergunta uma vez sobre a integração com o shell (Automática pré-selecionada, com o que ela faz e que envia um
  pequeno script para a sessão).
- Tudo vem pré-selecionado: Enter aplica, Esc pula. Pode ser reaberta em Configurações > Sobre.

</details>

## Atalhos padrão

Predefinição do Windows Terminal. O padrão nunca tira do shell as teclas Ctrl+letra simples. Todas as
teclas podem ser alteradas em Configurações > Teclado.

| Ação | Teclas |
|---|---|
| Paleta de comandos | Ctrl+Shift+P |
| Conexão rápida | Ctrl+Shift+N |
| Nova guia / duplicar guia | Ctrl+Shift+T / Ctrl+Shift+D |
| Nova guia de shell local | Ctrl+Shift+L |
| Fechar painel | Ctrl+Shift+W |
| Próxima / guia anterior | Ctrl+Tab / Ctrl+Shift+Tab |
| Ir para as guias de 1 a 8 | Ctrl+Alt+1 a 8 |
| Dividir à direita / abaixo | Alt+Shift++ / Alt+Shift+- |
| Mover o foco entre painéis | Alt+Setas |
| Redimensionar painel | Alt+Shift+Setas |
| Maximizar / restaurar painel | Ctrl+Shift+Z |
| Painel de arquivos | Ctrl+Shift+E |
| Copiar / colar | Ctrl+Shift+C / Ctrl+Shift+V |
| Pesquisar | Ctrl+Shift+F |
| Executar macro | Ctrl+Shift+M |
| Comando anterior / próximo (integração com o shell) | Ctrl+Seta para cima / Ctrl+Seta para baixo |
| Histórico de comandos | Ctrl+Shift+R |
| Aumentar / diminuir / redefinir zoom | Ctrl++ / Ctrl+- / Ctrl+0 |
| Rolar página para cima / para baixo | Ctrl+Shift+Pg Up / Pg Dn |
| Tela inteira | F11 |
| Configurações | Ctrl+, |

Na barra lateral: Enter abre, Shift+Enter abre em uma divisão, F2 edita, Del exclui, Alt+Seta para cima/para baixo move. Em uma guia RDP,
Ctrl+Alt+Home devolve o teclado ao Rift.

## Modelo de segurança

- **Os segredos nunca tocam o disco nem os registros.** Senhas, frases secretas de chaves e chaves privadas importadas ficam no
  Gerenciador de Credenciais do Windows (DPAPI, vinculado ao seu usuário do Windows). Os arquivos de configuração não têm segredos, então
  uma configuração vazada expõe apenas nomes de host. Os arquivos de configuração são gravados de forma atômica.
- **As chaves de host são verificadas com rigor** em `%USERPROFILE%\.ssh\known_hosts` (compartilhado com o OpenSSH,
  inclusive entradas com hash, `@revoked` e `[host]:port`). Hosts desconhecidos mostram a impressão digital e perguntam
  antes de você confiar. Uma chave alterada (também um tipo de chave alterado) ou uma chave revogada bloqueia a conexão
  antes da autenticação, mostra a impressão digital antiga e a nova e não grava nada. Não existe opção
  "aceitar tudo". Os certificados de servidor RDP são verificados da mesma forma; os certificados FTPS podem ser
  fixados.
- **Bloqueio opcional com o Windows Hello.** As senhas e chaves salvas exigem o Windows Hello (rosto, impressão digital ou
  PIN) novamente após N minutos de inatividade, um bloqueio do Windows ou suspensão. Desativado por padrão. Protege contra
  alguém no seu PC desbloqueado, não contra malware executado como você.
- **Arquivos de chave em caminhos de rede são recusados por padrão.** Abrir uma chave em um compartilhamento ou unidade de rede
  poderia enviar suas credenciais do Windows para esse servidor; uma configuração permite compartilhamentos confiáveis.
- **As chaves desbloqueadas permanecem bloqueadas por padrão.** "Lembrar chaves desbloqueadas" é opcional; com ele ativado, as
  chaves descriptografadas ficam somente na memória, até o Rift sair, e são descartadas quando você o desativa.
- **Nada é executado sozinho a partir de uma importação.** Perfis compartilhados e importações mostram comandos de inicialização,
  encaminhamentos de porta, hosts de salto e encaminhamento de agente e os desativam, a menos que você os permita; o encaminhamento de agente
  nunca é ativado por uma importação.
- **Uma configuração com defeito nunca é sobrescrita em silêncio.** Um arquivo editado à mão ou truncado é renomeado para
  `*.bad-<timestamp>` e o aplicativo inicia com uma faixa de erro.
- **Atualizações assinadas.** O Rift verifica as versões do GitHub por HTTPS (pode ser desativado). Cada versão inclui
  o instalador mais um pequeno manifesto `rift-release <version> <sha256 of installer>` assinado com uma chave
  ed25519 (`ssh-keygen -Y sign`, namespace `rift-release`). A chave pública é embutida no
  binário. O Rift verifica a assinatura e o hash, exige uma versão estritamente mais nova (sem downgrade) e não executa
  nada caso contrário. Você mesmo pode verificar um download com `ssh-keygen -Y verify`; a chave pública é
  `RELEASE_PUBKEY` em `src/update.rs`.
  Com "Instalar atualizações automaticamente" (ativado por padrão, somente enquanto a verificação está ativada), uma nova versão é
  baixada e verificada em segundo plano para `%LOCALAPPDATA%\Rift\updates`, uma notificação oferece
  "Reiniciar agora", e caso contrário ela é instalada silenciosamente quando você fecha o Rift. Logo antes de o instalador
  ser executado, o Rift bloqueia o arquivo e verifica a assinatura e o hash novamente, então um arquivo trocado no disco nunca é executado.
  Com a opção desativada, uma notificação oferece a instalação com um clique. O Rift reinicia por conta própria depois de
  "Reiniciar agora" ou "Instalar e reiniciar", nunca com direitos de administrador.
- **A integração com o shell digita somente um script fixo.** No modo Automática, o Rift envia uma linha fixa do
  binário (sem dados do usuário nem saída do servidor interpolados) somente para sessões de terminal SSH (nunca SFTP,
  FTP ou RDP), somente depois que o shell de logon se identificou como bash, zsh ou fish, nunca quando um comando de
  inicialização está definido e nunca quando o shell já envia marcas OSC 133. O que você digita nesses
  primeiros momentos é mantido na memória (no máximo 64 KiB, nunca registrado) e segue inalterado quando o shell
  está pronto, então não pode se misturar com o script. Se isso não der certo, sua entrada sai depois de
  alguns segundos sem configuração; Ctrl+C pula a espera. Um logon que pede uma senha ou qualquer outra coisa
  não recebe o script. Se a tela não mostra nenhum prompt após uma configuração com falha, somente a primeira linha da sua
  entrada é enviada, sem Enter, e o Rift avisa.
  O shell de outro usuário (`sudo su -`, `sudo -i`, `su - usuário`) também recebe o script, mas
  somente em uma linha vazia que pareça o prompt de um shell, nunca na pergunta da senha. O que você
  digita até lá, inclusive a senha, vai direto para o servidor e não é retido nem registrado. Esse
  shell recebe um nonce próprio, que perde a validade quando você sai dele, e desses comandos
  somente os de root entram no histórico.
  Nada é gravado no servidor. Automática é o padrão; você pode desativá-la na página de boas-vindas,
  nas configurações e por conexão. As linhas de comando vistas por ela são mantidas
  na memória para o seletor de histórico e nunca registradas. O trecho carrega um nonce aleatório por sessão;
  as linhas de comando e entradas de histórico informadas precisam dele, então a saída do servidor ou um shell aninhado não pode
  plantar comandos no histórico.
  (Por isso, o bash anterior ao 4.4 não tem histórico.)
  As entradas de histórico têm uma única linha, sem caracteres de controle ou bidi
  invisíveis, e são inseridas com colagem entre colchetes. As notificações do Windows omitem o comando
  a menos que você ative isso.
- A chave de assinatura das versões fica no PC do mantenedor, nunca no repositório nem no CI.

## Privacidade

O Rift não coleta nada e não tem contas. Além das suas próprias conexões, o único acesso à rede é
a verificação de atualização nas versões do GitHub, que pode ser desativada em Configurações.

## Desempenho

Build de release no Windows 11, medianas:

| | |
|---|---|
| Inicialização a frio até o primeiro quadro, 500 conexões em 20 pastas | **~260 ms** (código do próprio Rift: ~11 ms) |
| Logon com chave a 50 ms de latência até o shell estar pronto | **~435 ms** (OpenSSH para Windows: ~540 ms) |
| Logon com senha a 50 ms de latência | **~370 ms** |
| Host cujo endereço IPv6 não responde | **~265 ms** em vez de um tempo limite de 2 s |
| Ida e volta do eco, da tecla ao buffer de tela | **~66 µs**, as teclas nunca esperam pelo terminal |
| Taxa de saída | **~100 MiB/s**, processada fora da thread da interface, desenhada no próximo quadro |
| Ocioso com 5 sessões abertas | **~0,5 %** de um núcleo de CPU, **~25 MB** de memória privada |
| Instalador | **9 MiB**, um exe, sem runtime para instalar |

Como: nada lento no caminho de inicialização, a guia abre no mesmo clique da conexão, happy
eyeballs (RFC 8305) para IPv6/IPv4, solicitações de terminal e de shell enviadas juntas, RSA sem esperar
a lista de algoritmos do servidor, descriptografia de chaves fora das threads de rede, e o cursor só
pisca na janela ativa.

Todos os números e como reproduzi-los: [docs/benchmarks.md](docs/benchmarks.md).

## Instalação

Baixe `Rift-Setup-<version>.exe` na página de [Releases](https://github.com/MinecollYT/rift/releases)
e execute-o. Ele instala por usuário em `%LOCALAPPDATA%\Programs\Rift` sem direitos de administrador (a
pasta pode ser alterada). Desinstalar mantém suas configurações, a menos que você marque "remover configurações".

Modo portátil: um arquivo `rift.portable` ao lado de `rift.exe` mantém a configuração ao lado do exe.

O instalador ainda não tem assinatura Authenticode, então o SmartScreen avisa no primeiro download. Verifique a
assinatura da versão, como descrito em [Modelo de segurança](#modelo-de-segurança).

Requer o Windows 11 (x64).

## Perguntas frequentes

<details>
<summary><b>Posso importar minhas sessões do PuTTY, MobaXterm ou WinSCP?</b></summary>

Sim: PuTTY, MobaXterm, WinSCP, XPipe e `~/.ssh/config` (o menu de perfil da barra lateral ou a paleta
de comandos, "Importar de ..."). A página de boas-vindas oferece isso para a ferramenta de onde você vem quando encontra
as sessões dela. Uma pré-visualização mostra o que é importado e o que é ignorado; as senhas não são
aproveitadas.

</details>

<details>
<summary><b>O Rift usa meu <code>known_hosts</code> e minhas chaves existentes?</b></summary>

Sim. As chaves de host são lidas e gravadas em `%USERPROFILE%\.ssh\known_hosts`, o mesmo arquivo que o OpenSSH
usa. Os arquivos de chave são usados no lugar (somente o caminho é armazenado), e o agente OpenSSH do Windows e o Pageant
funcionam como identidades.

</details>

<details>
<summary><b>Onde fica minha configuração, e posso sincronizá-la?</b></summary>

`%APPDATA%\Rift` por padrão, ou qualquer pasta que você escolher em Configurações > Armazenamento, ou ao lado do exe no
modo portátil. Os arquivos não contêm segredos, então uma pasta sincronizada não tem problema; os segredos ficam no Gerenciador de
Credenciais de cada PC.

</details>

<details>
<summary><b>Posso usar o Rift no trabalho?</b></summary>

Veja [Licença](#licença). O Rift é somente para pessoas físicas. O uso no trabalho ou em uma empresa exige um
acordo escrito separado com o autor.

</details>

## Status e limitações conhecidas

O Rift é jovem. Coberto por testes automatizados: tratamento da configuração, lógica de chaves de host, o cliente SSH contra um
servidor em processo, SFTP e FTP/FTPS contra servidores de teste locais, emulação de terminal e blocos de
comando, importações, compartilhamento de perfil, verificação de atualização assinada. Testes de integração opcionais executam
caminhos de SSH, SFTP, FTP/FTPS, RDP, chaves e importação contra OpenSSH, vsftpd, xrdp e puttygen reais no Docker,
e a integração com o shell em bash, zsh e fish reais. Cada exibição foi verificada em três
rodadas de auditoria por capturas de tela (inglês e alemão, claro e escuro).

Limites:

- Somente Windows 11 x64. Sem assinatura Authenticode (aviso do SmartScreen).
- A maioria dos recursos adicionados em 2026-12-13 (paleta, conexão rápida, janelas, shells locais, painel de arquivos, guias
  SFTP, gerenciador de chaves, ferramentas, registro, realce, encaminhamento de agente, Windows Hello, RDP, encaixe,
  integração com o shell), a ordem por arrastar e soltar na barra lateral e o Desfazer da exclusão (2026-12-14) têm
  testes automatizados para a lógica deles, mas ainda não foram testados manualmente, clique a clique, contra servidores reais.
- RDP: ainda não testado manualmente contra um host Windows com NLA. Sem áudio, redirecionamento de unidades, RD
  Gateway ou Kerberos; somente área de transferência de texto. Contra o xrdp (sem NLA), uma senha incorreta termina na
  própria tela de logon do xrdp, então o Rift não consegue mostrá-la como erro de autenticação (com o Windows e NLA, mostra).
- Integração com o shell: a marca de um comando é descartada quando estreitar a janela corta a célula marcada.
  O bash não informa a própria linha de comando, então o Rift a lê da tela; com um locale incorreto
  no servidor, uma linha quebrada pode sair cortada.
- Painel de arquivos: ainda sem envio ou download de pastas.
- Divisões e guias para o mesmo servidor abrem cada uma a própria conexão SSH.
- Importação do Royal TS e do mRemoteNG: ainda não (eles precisam de arquivos de exportação). Sem sincronização na nuvem (de propósito).
- O `cargo audit` não relata vulnerabilidades. Ele avisa apenas sobre crates transitivos: `atomic-polyfill`,
  `instant`, `paste`, `pin-utils`, `rustls-pemfile`, `ttf-parser`, `zbus_names`,
  `zvariant`, `zvariant_derive` sem manutenção (principalmente via GPUI), e avisos de unsoundness para `heapless` 0.7 (via
  o suporte a smart card do IronRDP).

## Compilar a partir do código-fonte

Você precisa do Windows 11, da toolchain estável do Rust (o rustup a escolhe a partir de `rust-toolchain.toml`) e das
Build Tools do MSVC com um Windows SDK. Compilar para o seu uso pessoal é permitido. Distribuir builds
ou versões modificadas não é permitido (veja [Licença](#licença)).

```
cargo build --release
cargo test
```

Servidores de teste para experimentar:

- `cargo run --example echo_server` inicia um servidor de teste SSH local na porta 2222 (senha `test`).
- `cargo run --example demo_server` é o servidor por trás das capturas de tela: ele escuta em 127.0.0.2
  a 127.0.0.5 na porta 22, aceita qualquer usuário com a senha `test` ou qualquer chave, responde a alguns comandos
  (`fastfetch`, `htop`, `df -h`, `git pull`, ...) com marcas de integração com o shell, alimenta os widgets de
  servidor e serve uma pequena raiz web falsa por SFTP.
- `scripts/audit-tour.ps1 -Out <folder> -Readme` recria as capturas de tela do README com um perfil de demonstração
  em uma configuração portátil isolada (recurso `audit-tour` somente para desenvolvimento, nunca em builds de release). Com
  `-Lang de`, ele gera as imagens em alemão para `docs/screenshots/de/`. Sem
  `-Readme`, ele captura todas as exibições para uma verificação visual.
- `scripts/docker-tests.ps1` executa os testes de integração contra OpenSSH, vsftpd, xrdp e
  puttygen reais no Docker (opcional, precisa do Docker, cerca de 1 min; remove os contêineres depois).

## Créditos

Construído sobre [GPUI](https://www.gpui.rs/), [gpui-component](https://github.com/longbridge/gpui-kit),
[russh](https://github.com/warp-tech/russh), [alacritty_terminal](https://github.com/alacritty/alacritty),
[IronRDP](https://github.com/Devolutions/IronRDP) e muitos outros crates de código aberto. Licenças e
fontes: [THIRD_PARTY.md](THIRD_PARTY.md); o instalador adiciona cada texto de licença como
`THIRD_PARTY_LICENSES.txt`; Configurações > Sobre abre os arquivos de licença. O Rift não copia código de projetos GPL ou AGPL. O visual é inspirado no
[Arke](https://github.com/Koimsurai/Arke) e reconstruído do zero.

## Licença

[PolyForm Strict 1.0.0](LICENSE): somente uso pessoal. Você não pode alterar nem redistribuir o código ou
o programa. Todos os outros direitos reservados. O uso comercial só é possível mediante acordo escrito separado;
entre em contato com o autor pelo [GitHub](https://github.com/MinecollYT).

## Aviso sobre IA

O Rift é feito com o Claude, mas testado por um humano normal :)
