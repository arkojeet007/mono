// SPDX-License-Identifier: MPL-2.0

//! Koru Projects labels and messages in all eight supported languages.
//!
//! Each row has exactly eight strings in [`Lang::ALL`] order:
//! English, Spanish, Brazilian Portuguese, German, French, Arabic,
//! Simplified Chinese, Japanese.

use crate::Lang;

macro_rules! catalog {
    ($($key:ident => $row:expr),+ $(,)?) => {
        /// A Koru Projects label or message, available in every supported language.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        #[repr(usize)]
        pub enum Key { $($key),+ }

        impl Key {
            /// All keys in catalog order.
            pub const ALL: &'static [Self] = &[$(Self::$key),+];
        }

        const ROWS: &[[&str; 8]] = &[$($row),+];
    };
}

catalog! {
    LoadingWorktrees => ["Loading worktrees…", "Cargando árboles de trabajo…", "Carregando árvores de trabalho…", "Arbeitsbäume werden geladen…", "Chargement des arbres de travail…", "جارٍ تحميل أشجار العمل…", "正在加载工作树…", "作業ツリーを読み込み中…"],
    StillLoadingWorktrees => ["Still loading worktrees…", "Aún se están cargando los árboles de trabajo…", "Ainda carregando árvores de trabalho…", "Arbeitsbäume werden noch geladen…", "Chargement des arbres de travail en cours…", "لا يزال تحميل أشجار العمل جاريًا…", "仍在加载工作树…", "作業ツリーの読み込みを継続中…"],
    RetryWorktrees => ["Retry loading worktrees", "Reintentar cargar los árboles de trabajo", "Tentar carregar as árvores de trabalho novamente", "Arbeitsbäume erneut laden", "Réessayer de charger les arbres de travail", "إعادة محاولة تحميل أشجار العمل", "重新加载工作树", "作業ツリーの読み込みを再試行"],
    Title => ["Projects", "Proyectos", "Projetos", "Projekte", "Projets", "المشاريع", "项目", "プロジェクト"],
    NewWorktree => ["New worktree", "Nuevo árbol de trabajo", "Nova árvore de trabalho", "Neuer Worktree", "Nouvel arbre de travail", "شجرة عمل جديدة", "新建工作树", "新しいワークツリー"],
    RemoveWorktree => ["Remove worktree", "Eliminar árbol de trabajo", "Remover árvore de trabalho", "Worktree entfernen", "Supprimer l’arbre de travail", "إزالة شجرة العمل", "移除工作树", "ワークツリーを削除"],
    OpenTerminal => ["Open terminal", "Abrir terminal", "Abrir terminal", "Terminal öffnen", "Ouvrir le terminal", "فتح الطرفية", "打开终端", "ターミナルを開く"],
    StartAgent => ["Start agent", "Iniciar agente", "Iniciar agente", "Agent starten", "Démarrer l’agent", "بدء الوكيل", "启动代理", "エージェントを開始"],
    StartAgentAnyway => ["Start agent anyway", "Iniciar agente de todos modos", "Iniciar agente mesmo assim", "Agent trotzdem starten", "Démarrer l’agent quand même", "بدء الوكيل على أي حال", "仍然启动代理", "そのままエージェントを開始"],
    SendTask => ["Send task", "Enviar tarea", "Enviar tarefa", "Aufgabe senden", "Envoyer la tâche", "إرسال المهمة", "发送任务", "タスクを送信"],
    PendingTaskLabel => ["Pending task", "Tarea pendiente", "Tarefa pendente", "Ausstehende Aufgabe", "Tâche en attente", "مهمة معلّقة", "待处理任务", "保留中のタスク"],
    FromBase => ["from", "desde", "de", "von", "depuis", "من", "基于", "ベース:"],
    LocalCopyFallback => ["local copy — fetch failed", "copia local — falló la actualización", "cópia local — falha ao buscar", "lokale Kopie — Abruf fehlgeschlagen", "copie locale — échec de récupération", "نسخة محلية — فشل الجلب", "本地副本 — 拉取失败", "ローカルコピー — 取得に失敗"],
    TaskFieldLabel => ["Task", "Tarea", "Tarefa", "Aufgabe", "Tâche", "المهمة", "任务", "タスク"],
    TaskPlaceholder => ["Describe what the agent should build or fix", "Describe lo que el agente debe construir o corregir", "Descreva o que o agente deve criar ou corrigir", "Beschreibe, was der Agent bauen oder beheben soll", "Décrivez ce que l’agent doit créer ou corriger", "صف ما يجب على الوكيل بناؤه أو إصلاحه", "描述代理需要构建或修复的内容", "エージェントに実装・修正してほしい内容を入力"],
    WorktreeNameLabel => ["Worktree & branch name", "Nombre del árbol y rama", "Nome da árvore e branch", "Worktree- & Branch-Name", "Nom de l’arbre et de la branche", "اسم شجرة العمل والفرع", "工作树与分支名称", "ワークツリーとブランチ名"],
    BaseBranchLabel => ["Base branch", "Rama base", "Branch base", "Basis-Branch", "Branche de base", "الفرع الأساسي", "基准分支", "ベースブランチ"],
    AgentLabel => ["Agent", "Agente", "Agente", "Agent", "Agent", "الوكيل", "代理", "エージェント"],
    NoAgentsAvailable => ["No agents available", "No hay agentes disponibles", "Nenhum agente disponível", "Keine Agenten verfügbar", "Aucun agent disponible", "لا يوجد وكلاء متاحون", "没有可用的代理", "利用可能なエージェントがありません"],
    AgentNotReady => ["Not ready", "No listo", "Não pronto", "Nicht bereit", "Non prêt", "غير جاهز", "未就绪", "未準備"],
    InvalidWorktreeName => ["Enter a valid worktree and branch name", "Introduce un nombre válido de árbol y rama", "Informe um nome válido de árvore e branch", "Gib einen gültigen Worktree- und Branch-Namen ein", "Saisissez un nom d’arbre et de branche valide", "أدخل اسمًا صالحًا لشجرة العمل والفرع", "请输入有效的工作树和分支名称", "有効なワークツリーおよびブランチ名を入力してください"],
    CreateAction => ["Create", "Crear", "Criar", "Erstellen", "Créer", "إنشاء", "创建", "作成"],
    Creating => ["Creating…", "Creando…", "Criando…", "Wird erstellt…", "Création…", "جارٍ الإنشاء…", "正在创建…", "作成中…"],
    Cancel => ["Cancel", "Cancelar", "Cancelar", "Abbrechen", "Annuler", "إلغاء", "取消", "キャンセル"],
    CheckingRemoval => ["Checking worktree for uncommitted changes and submodules…", "Comprobando cambios sin confirmar y submódulos…", "Verificando alterações não confirmadas e submódulos…", "Worktree wird auf uncommittete Änderungen und Submodule geprüft…", "Vérification des modifications non validées et des sous-modules…", "جارٍ فحص التغييرات غير المثبّتة والوحدات الفرعية…", "正在检查未提交的更改和子模块…", "未コミットの変更とサブモジュールを確認しています…"],
    RemovalRefusedHeading => ["Cannot remove: commits would be lost", "No se puede eliminar: se perderían commits", "Não é possível remover: commits seriam perdidos", "Entfernen nicht möglich: Commits würden verloren gehen", "Suppression impossible : des commits seraient perdus", "لا يمكن الإزالة: ستُفقد التعديلات المثبّتة", "无法移除：将会丢失提交", "削除できません：コミットが失われます"],
    RefusedDetachedHead => ["Detached HEAD has commits on no branch — create a branch and push it first.", "HEAD separado tiene commits sin rama — crea una rama y súbela primero.", "HEAD destacado tem commits sem branch — crie uma branch e envie primeiro.", "Detached HEAD hat Commits ohne Branch — erstelle zuerst einen Branch und pushe ihn.", "HEAD détaché contient des commits sans branche — créez une branche et poussez-la d’abord.", "يحتوي HEAD المنفصل على تعديلات بلا فرع — أنشئ فرعًا وادفعه أولًا.", "分离头指针包含未在任何分支上的提交 — 请先创建分支并推送。", "デタッチされた HEAD にブランチに属さないコミットがあります — 先にブランチを作成してプッシュしてください。"],
    RefusedSubmodule => ["Submodule has unpushed commits — push it on a branch first", "El submódulo tiene commits sin subir — súbelo en una rama primero", "O submódulo tem commits não enviados — envie em uma branch primeiro", "Submodul hat ungepushte Commits — pushe es zuerst auf einem Branch", "Le sous-module a des commits non poussés — poussez-le d’abord sur une branche", "تحتوي الوحدة الفرعية على تعديلات غير مدفوعة — ادفعها على فرع أولًا", "子模块包含未推送的提交 — 请先在分支上推送", "サブモジュールに未プッシュのコミットがあります — 先にブランチへプッシュしてください"],
    StopsSessionsLabel => ["Stops running sessions", "Detendrá las sesiones activas", "Interromperá sessões em execução", "Stoppt laufende Sitzungen", "Arrêtera les sessions en cours", "سيوقف الجلسات الجارية", "将停止运行中的会话", "実行中のセッションを停止します"],
    UncommittedFilesLabel => ["Uncommitted & untracked files", "Archivos sin confirmar ni rastrear", "Arquivos não confirmados e não rastreados", "Uncommittete & ungetrackte Dateien", "Fichiers non validés et non suivis", "ملفات غير مثبّتة وغير متتبّعة", "未提交和未跟踪的文件", "未コミットおよび未追跡のファイル"],
    IgnoredFilesLabel => ["Ignored files that will be deleted", "Archivos ignorados que se eliminarán", "Arquivos ignorados que serão excluídos", "Ignorierte Dateien, die gelöscht werden", "Fichiers ignorés qui seront supprimés", "ملفات متجاهلة سيتم حذفها", "将被删除的已忽略文件", "削除される無視ファイル"],
    RemoveOtherProgramsWarning => ["Close editors and other programs using this folder. Anything they save during removal is deleted with it.", "Cierra editores y otros programas que usen esta carpeta. Todo lo que guarden durante la eliminación se borrará con ella.", "Feche editores e outros programas usando esta pasta. Tudo o que salvarem durante a remoção será excluído com ela.", "Schließe Editoren und andere Programme, die diesen Ordner nutzen. Alles, was während des Entfernens gespeichert wird, wird mitgelöscht.", "Fermez les éditeurs et autres programmes utilisant ce dossier. Tout ce qu’ils enregistrent pendant la suppression sera supprimé avec lui.", "أغلق المحررات والبرامج الأخرى التي تستخدم هذا المجلد. أي شيء تحفظه أثناء الإزالة سيُحذف معه.", "请关闭正在使用此文件夹的编辑器和其他程序。移除期间保存的任何内容都将随文件夹一同删除。", "このフォルダを使用しているエディタや他のプログラムを閉じてください。削除中に保存された内容はフォルダごと削除されます。"],
    DeleteBranchToo => ["Delete branch too", "Eliminar también la rama", "Excluir a branch também", "Branch ebenfalls löschen", "Supprimer aussi la branche", "حذف الفرع أيضًا", "同时删除分支", "ブランチも削除する"],
    RemoveAction => ["Remove", "Eliminar", "Remover", "Entfernen", "Supprimer", "إزالة", "移除", "削除"],
    RemoveAnyway => ["Remove anyway", "Eliminar de todos modos", "Remover mesmo assim", "Trotzdem entfernen", "Supprimer quand même", "الإزالة على أي حال", "仍然移除", "強制的に削除"],
    ShowInFolder => ["Show in folder", "Mostrar en carpeta", "Mostrar na pasta", "Im Ordner anzeigen", "Afficher dans le dossier", "إظهار في المجلد", "在文件夹中显示", "フォルダで表示"],
    FilesRemainLabel => ["Worktree was unlisted, but files remain at", "El árbol se desregistró, pero quedan archivos en", "A árvore foi desregistrada, mas restam arquivos em", "Worktree wurde ausgetragen, aber Dateien verbleiben unter", "L’arbre a été retiré, mais des fichiers restent dans", "تمت إزالة تسجيل شجرة العمل، لكن بقيت ملفات في", "工作树已取消注册，但以下路径仍有残留文件", "ワークツリーは登録解除されましたが、ファイルが残っています"],
    NeedsGitMessage => ["Projects need Git 2.36 or later", "Los proyectos necesitan Git 2.36 o posterior", "Os projetos precisam do Git 2.36 ou posterior", "Projekte benötigen Git 2.36 oder neuer", "Les projets nécessitent Git 2.36 ou une version ultérieure", "تتطلب المشاريع إصدار Git 2.36 أو أحدث", "项目需要 Git 2.36 或更高版本", "プロジェクトには Git 2.36 以降が必要です"],
    NotStarted => ["Not started", "No iniciado", "Não iniciado", "Nicht gestartet", "Non démarré", "لم يبدأ", "未启动", "未開始"],
    TaskUnreadable => ["Task unreadable", "Tarea ilegible", "Tarefa ilegível", "Aufgabe unlesbar", "Tâche illisible", "المهمة غير قابلة للقراءة", "任务无法读取", "タスクを読み取れません"],
    FolderMissing => ["Folder missing", "Carpeta faltante", "Pasta ausente", "Ordner fehlt", "Dossier manquant", "المجلد مفقود", "文件夹缺失", "フォルダが見つかりません"],
    SetupFailed => ["Setup failed", "Falló la configuración", "Falha na configuração", "Einrichtung fehlgeschlagen", "Échec de la configuration", "فشل الإعداد", "初始化失败", "セットアップに失敗しました"],
    ChatRunsInAnotherFolder => ["This chat runs in another folder", "Este chat se ejecuta en otra carpeta", "Este chat é executado em outra pasta", "Dieser Chat läuft in einem anderen Ordner", "Ce chat s’exécute dans un autre dossier", "تعمل هذه المحادثة في مجلد آخر", "此聊天在另一个文件夹中运行", "このチャットは別のフォルダで実行されています"],
    OtherSessions => ["Other sessions", "Otras sesiones", "Outras sessões", "Andere Sitzungen", "Autres sessions", "جلسات أخرى", "其他会话", "その他のセッション"],
    NewProject => ["New project", "Nuevo proyecto", "Novo projeto", "Neues Projekt", "Nouveau projet", "مشروع جديد", "新建项目", "新しいプロジェクト"],
    RemoveProject => ["Remove project", "Quitar proyecto", "Remover projeto", "Projekt entfernen", "Retirer le projet", "إزالة المشروع", "移除项目", "プロジェクトを削除"],
    RemoveProjectTitle => ["Remove this project?", "¿Quitar este proyecto?", "Remover este projeto?", "Dieses Projekt entfernen?", "Retirer ce projet ?", "إزالة هذا المشروع؟", "移除此项目？", "このプロジェクトを削除しますか？"],
    RemoveProjectBody => ["The project will be removed from Koru. Nothing on disk is deleted.", "El proyecto se quitará de Koru. No se eliminará nada del disco.", "O projeto será removido do Koru. Nada será excluído do disco.", "Das Projekt wird aus Koru entfernt. Auf der Festplatte wird nichts gelöscht.", "Le projet sera retiré de Koru. Rien ne sera supprimé sur le disque.", "ستتم إزالة المشروع من Koru. لن يُحذف أي شيء من القرص.", "该项目将从 Koru 中移除。不会删除磁盘上的任何文件。", "このプロジェクトを Koru から削除します。ディスク上のファイルは削除されません。"],
    RemoveProjectRunningTitle => ["Stop sessions and remove project?", "¿Detener sesiones y quitar proyecto?", "Interromper sessões e remover projeto?", "Sitzungen stoppen und Projekt entfernen?", "Arrêter les sessions et retirer le projet ?", "إيقاف الجلسات وإزالة المشروع؟", "停止会话并移除项目？", "セッションを停止してプロジェクトを削除しますか？"],
    RemoveProjectRunningBody => ["This project has running sessions: {sessions}. Stop them and remove the project from Koru? Nothing on disk is deleted.", "Este proyecto tiene sesiones en ejecución: {sessions}. ¿Detenerlas y quitar el proyecto de Koru? No se eliminará nada del disco.", "Este projeto tem sessões em execução: {sessions}. Interrompê-las e remover o projeto do Koru? Nada será excluído do disco.", "Dieses Projekt hat laufende Sitzungen: {sessions}. Stoppen und das Projekt aus Koru entfernen? Auf der Festplatte wird nichts gelöscht.", "Ce projet a des sessions en cours : {sessions}. Les arrêter et retirer le projet de Koru ? Rien ne sera supprimé sur le disque.", "يحتوي هذا المشروع على جلسات قيد التشغيل: {sessions}. هل تريد إيقافها وإزالة المشروع من Koru؟ لن يُحذف أي شيء من القرص.", "此项目有正在运行的会话：{sessions}。停止它们并将此项目从 Koru 中移除吗？不会删除磁盘上的任何文件。", "このプロジェクトには実行中のセッションがあります: {sessions}。これらを停止してプロジェクトを Koru から削除しますか？ディスク上のファイルは削除されません。"],
    StopSessionsAndRemove => ["Stop sessions & remove", "Detener y quitar", "Interromper e remover", "Stoppen & entfernen", "Arrêter et retirer", "إيقاف وإزالة", "停止并移除", "停止して削除"],
    OpenProjectTab => ["Open project", "Abrir proyecto", "Abrir projeto", "Projekt öffnen", "Ouvrir un projet", "فتح مشروع", "打开项目", "プロジェクトを開く"],
    OpenProjectTitle => ["Open a project", "Abre un proyecto", "Abra um projeto", "Projekt öffnen", "Ouvrir un projet", "افتح مشروعًا", "打开项目", "プロジェクトを開く"],
    OpenProjectBody => ["Turn a local folder or Git repository into a project in Koru. Work with AI agents on your project files, manage agent sessions, and use Koru Bots to guide and automate their work.", "Convierte una carpeta local o un repositorio Git en un proyecto de Koru. Trabaja con agentes de IA en los archivos del proyecto, gestiona sus sesiones y usa los Bots de Koru para guiar y automatizar su trabajo.", "Transforme uma pasta local ou um repositório Git em um projeto no Koru. Trabalhe com agentes de IA nos arquivos do projeto, gerencie as sessões deles e use os Bots do Koru para orientar e automatizar o trabalho.", "Mach aus einem lokalen Ordner oder Git-Repository ein Projekt in Koru. Arbeite mit KI-Agenten an den Projektdateien, verwalte ihre Sitzungen und lass Koru-Bots ihre Arbeit anleiten und automatisieren.", "Faites d’un dossier local ou d’un dépôt Git un projet dans Koru. Travaillez avec des agents IA sur les fichiers du projet, gérez leurs sessions et utilisez les Bots Koru pour guider et automatiser leur travail.", "حوّل مجلدًا محليًا أو مستودع Git إلى مشروع في Koru. اعمل مع وكلاء الذكاء الاصطناعي على ملفات مشروعك، وأدِر جلساتهم، واستخدم بوتات Koru لتوجيه عملهم وأتمتته.", "把本地文件夹或 Git 仓库变成 Koru 中的项目。与 AI 代理一起处理项目文件，管理代理会话，并用 Koru Bot 引导和自动化它们的工作。", "ローカルフォルダーや Git リポジトリを Koru のプロジェクトにします。AI エージェントとプロジェクトのファイルに取り組み、セッションを管理し、Koru の Bot で作業を導いて自動化できます。"],
    OpenFolder => ["Open project", "Abrir proyecto", "Abrir projeto", "Projekt öffnen", "Ouvrir un projet", "فتح مشروع", "打开项目", "プロジェクトを開く"],
    NewSession => ["New session", "Nueva sesión", "Nova sessão", "Neue Sitzung", "Nouvelle session", "جلسة جديدة", "新建会话", "新しいセッション"],
    WorktreeFolderLabel => ["Worktree folder", "Carpeta del árbol de trabajo", "Pasta da árvore de trabalho", "Worktree-Ordner", "Dossier de l’arbre de travail", "مجلد شجرة العمل", "工作树文件夹", "ワークツリーのフォルダー"],
    WorktreeFolderHint => ["Koru creates a new Git worktree and branch in this folder.", "Koru crea un nuevo árbol de trabajo de Git y una rama en esta carpeta.", "O Koru cria uma nova árvore de trabalho do Git e uma branch nesta pasta.", "Koru legt in diesem Ordner einen neuen Git-Worktree und Branch an.", "Koru crée un nouvel arbre de travail Git et une branche dans ce dossier.", "ينشئ Koru شجرة عمل Git وفرعًا جديدين في هذا المجلد.", "Koru 会在此文件夹中创建新的 Git 工作树和分支。", "Koru はこのフォルダーに新しい Git ワークツリーとブランチを作成します。"],
    StartInLabel => ["Start in", "Empezar en", "Começar em", "Starten in", "Démarrer dans", "البدء في", "启动方式", "開始方法"],
    StartInChat => ["Chat", "Chat", "Chat", "Chat", "Discussion", "محادثة", "聊天", "チャット"],
    StartInTerminal => ["Terminal", "Terminal", "Terminal", "Terminal", "Terminal", "الطرفية", "终端", "ターミナル"],
    StartInHint => ["Chat shows the agent's steps and asks before it runs things. Terminal is the agent's own command line.", "El chat muestra los pasos del agente y pregunta antes de ejecutar algo. La terminal es la línea de comandos propia del agente.", "O chat mostra os passos do agente e pergunta antes de executar algo. O terminal é a linha de comando do próprio agente.", "Der Chat zeigt die Schritte des Agenten und fragt, bevor er etwas ausführt. Das Terminal ist die eigene Befehlszeile des Agenten.", "La discussion montre les étapes de l’agent et demande avant d’exécuter quoi que ce soit. Le terminal est la ligne de commande propre à l’agent.", "تعرض المحادثة خطوات الوكيل وتسأل قبل تشغيل أي شيء. الطرفية هي سطر الأوامر الخاص بالوكيل.", "聊天会显示代理的步骤，并在运行操作前询问。终端是代理自己的命令行。", "チャットはエージェントの手順を表示し、実行前に確認します。ターミナルはエージェント自身のコマンドラインです。"],
    CreateWorktree => ["Create worktree", "Crear árbol de trabajo", "Criar árvore de trabalho", "Worktree erstellen", "Créer l’arbre de travail", "إنشاء شجرة العمل", "创建工作树", "ワークツリーを作成"],
    StartSession => ["Start session", "Iniciar sesión de agente", "Iniciar sessão", "Sitzung starten", "Démarrer la session", "بدء الجلسة", "启动会话", "セッションを開始"],
    Starting => ["Starting…", "Iniciando…", "Iniciando…", "Wird gestartet…", "Démarrage…", "جارٍ البدء…", "正在启动…", "開始中…"],
    FastMode => ["Fast", "Rápido", "Rápido", "Schnell", "Rapide", "سريع", "快速", "高速"],
    SessionsUnavailable => ["Koru cannot reach its session service. Try again in a moment.", "Koru no puede conectar con su servicio de sesiones. Inténtalo de nuevo en un momento.", "O Koru não consegue acessar o serviço de sessões. Tente novamente em instantes.", "Koru erreicht seinen Sitzungsdienst nicht. Versuch es gleich noch einmal.", "Koru ne parvient pas à joindre son service de sessions. Réessayez dans un instant.", "يتعذر على Koru الوصول إلى خدمة الجلسات. حاول مرة أخرى بعد قليل.", "Koru 无法连接会话服务。请稍后重试。", "Koru がセッションサービスに接続できません。しばらくしてからもう一度お試しください。"],
    CreatingNamed => ["Creating {name}", "Creando {name}", "Criando {name}", "{name} wird erstellt", "Création de {name}", "جارٍ إنشاء {name}", "正在创建 {name}", "{name} を作成中"],
    CouldNotCreateNamed => ["Couldn’t create {name}", "No se pudo crear {name}", "Não foi possível criar {name}", "{name} konnte nicht erstellt werden", "Impossible de créer {name}", "تعذر إنشاء {name}", "无法创建 {name}", "{name} を作成できませんでした"],
    StepCheckName => ["Check the name", "Comprobar el nombre", "Verificar o nome", "Namen prüfen", "Vérifier le nom", "التحقق من الاسم", "检查名称", "名前を確認"],
    StepFetch => ["Fetch {ref}", "Obtener {ref}", "Buscar {ref}", "{ref} abrufen", "Récupérer {ref}", "جلب {ref}", "获取 {ref}", "{ref} を取得"],
    StepCheckout => ["Check out files", "Extraer los archivos", "Extrair os arquivos", "Dateien auschecken", "Extraire les fichiers", "استخراج الملفات", "检出文件", "ファイルをチェックアウト"],
    StepSave => ["Save the worktree", "Guardar el árbol de trabajo", "Salvar a árvore de trabalho", "Worktree speichern", "Enregistrer l’arbre de travail", "حفظ شجرة العمل", "保存工作树", "ワークツリーを保存"],
    StepSetup => ["Run setup", "Ejecutar la configuración", "Executar a configuração", "Einrichtung ausführen", "Lancer la configuration", "تشغيل الإعداد", "运行初始化", "セットアップを実行"],
    StepStartAgent => ["Start {agent}", "Iniciar {agent}", "Iniciar {agent}", "{agent} starten", "Démarrer {agent}", "بدء {agent}", "启动 {agent}", "{agent} を開始"],
    FilesProgress => ["{done} of {total} files", "{done} de {total} archivos", "{done} de {total} arquivos", "{done} von {total} Dateien", "{done} sur {total} fichiers", "{done} من {total} ملف", "{done} / {total} 个文件", "{done} / {total} ファイル"],
    FetchUsedLocalCopy => ["Couldn’t reach the remote; used the local copy", "No se pudo contactar con el remoto; se usó la copia local", "Não foi possível acessar o remoto; a cópia local foi usada", "Remote nicht erreichbar; lokale Kopie verwendet", "Dépôt distant injoignable ; copie locale utilisée", "تعذر الوصول إلى المستودع البعيد؛ استُخدمت النسخة المحلية", "无法连接远程仓库；已使用本地副本", "リモートに接続できないため、ローカルのコピーを使用しました"],
    BackToForm => ["Back to form", "Volver al formulario", "Voltar ao formulário", "Zurück zum Formular", "Retour au formulaire", "العودة إلى النموذج", "返回表单", "フォームに戻る"],
    Retry => ["Retry", "Reintentar", "Tentar novamente", "Erneut versuchen", "Réessayer", "إعادة المحاولة", "重试", "再試行"],
    CreateFailedShort => ["Failed", "Falló", "Falhou", "Fehlgeschlagen", "Échec", "فشل", "失败", "失敗"],
    ResetWorktreeOrder => ["Reset worktree order", "Restablecer orden de árboles", "Redefinir ordem das árvores", "Worktree-Reihenfolge zurücksetzen", "Réinitialiser l’ordre des arbres", "إعادة تعيين ترتيب أشجار العمل", "重置工作树顺序", "ワークツリーの並び順をリセット"],
    ResetSessionOrder => ["Reset session order", "Restablecer orden de sesiones", "Redefinir ordem das sessões", "Sitzungsreihenfolge zurücksetzen", "Réinitialiser l’ordre des sessions", "إعادة تعيين ترتيب الجلسات", "重置会话顺序", "セッションの並び順をリセット"],
    HideInactiveWorktrees => ["Hide inactive worktrees", "Ocultar árboles inactivos", "Ocultar árvores inativas", "Inaktive Worktrees ausblenden", "Masquer les arbres inactifs", "إخفاء أشجار العمل غير النشطة", "隐藏非活动工作树", "非アクティブなワークツリーを隠す"],
    ShowAllWorktrees => ["Show all worktrees", "Mostrar todos los árboles", "Mostrar todas as árvores", "Alle Worktrees anzeigen", "Afficher tous les arbres", "إظهار كل أشجار العمل", "显示所有工作树", "すべてのワークツリーを表示"],
    InactiveWorktreesHidden => ["{count} inactive hidden", "{count} inactivos ocultos", "{count} inativos ocultos", "{count} inaktive ausgeblendet", "{count} inactifs masqués", "{count} غير نشطة مخفية", "已隐藏 {count} 个非活动项", "非アクティブ {count} 件を非表示"],
    ShowAction => ["Show", "Mostrar", "Mostrar", "Anzeigen", "Afficher", "إظهار", "显示", "表示"],
}

/// Look up a Koru Projects string in `lang`. Never allocates and never falls back.
pub fn t(lang: Lang, key: Key) -> &'static str {
    ROWS[key as usize][lang as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_key_is_non_empty_in_all_eight_languages() {
        for &key in Key::ALL {
            for lang in Lang::ALL {
                let text = t(lang, key);
                assert!(
                    !text.trim().is_empty(),
                    "empty translation for {key:?} in {lang:?}"
                );
            }
        }
    }
}
