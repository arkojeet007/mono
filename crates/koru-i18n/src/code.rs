// SPDX-License-Identifier: MPL-2.0

//! Koru Code labels and messages in all eight supported languages.
//!
//! Each row has exactly eight strings in [`Lang::ALL`] order:
//! English, Spanish, Brazilian Portuguese, German, French, Arabic,
//! Simplified Chinese, Japanese.

use crate::Lang;

macro_rules! catalog {
    ($($key:ident => $row:expr),+ $(,)?) => {
        /// A Koru Code label or message, available in every supported language.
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
    Title => ["Code", "Código", "Código", "Code", "Code", "البرمجة", "代码", "コード"],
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
    SaveAction => ["Save", "Guardar", "Salvar", "Speichern", "Enregistrer", "حفظ", "保存", "保存"],
    ProjectSettings => ["Project Git settings", "Configuración de Git del proyecto", "Configurações do Git do projeto", "Projekt-Git-Einstellungen", "Paramètres Git du projet", "إعدادات Git للمشروع", "项目 Git 设置", "プロジェクトの Git 設定"],
    WorktreeFolderLabel => ["Worktree folder (default: .wt)", "Carpeta de árboles (predeterminado: .wt)", "Pasta de árvores (padrão: .wt)", "Worktree-Ordner (Standard: .wt)", "Dossier des arbres (par défaut : .wt)", "مجلد أشجار العمل (الافتراضي: .wt)", "工作树目录（默认：.wt）", "ワークツリーフォルダ（既定: .wt）"],
    SetupCommandLabel => ["Setup command (optional)", "Comando de configuración (opcional)", "Comando de configuração (opcional)", "Einrichtungsbefehl (optional)", "Commande de configuration (facultative)", "أمر الإعداد (اختياري)", "初始化命令（可选）", "セットアップコマンド（任意）"],
    SetupFailFastHint => ["Koru checks only the exit code; use one script that stops on its first error.", "Koru solo comprueba el código de salida; usa un script que se detenga en el primer error.", "O Koru verifica apenas o código de saída; use um script que pare no primeiro erro.", "Koru prüft nur den Exit-Code; verwende ein Skript, das beim ersten Fehler stoppt.", "Koru vérifie uniquement le code de sortie ; utilisez un script qui s’arrête à la première erreur.", "يتحقق Koru من رمز الخروج فقط؛ استخدم نصًا برمجيًا يتوقف عند أول خطأ.", "Koru 仅检查退出码；建议使用遇到首个错误即中止的单个脚本。", "Koru は終了コードのみを確認します。最初のエラーで停止するスクリプトを使用してください。"],
    BranchPrefixLabel => ["Branch prefix (optional)", "Prefijo de rama (opcional)", "Prefixo de branch (opcional)", "Branch-Präfix (optional)", "Préfixe de branche (facultatif)", "بادئة الفرع (اختياري)", "分支前缀（可选）", "ブランチ接頭辞（任意）"],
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
    NeedsGitMessage => ["Koru Code needs Git 2.36 or later", "Koru Code necesita Git 2.36 o posterior", "O Koru Code precisa do Git 2.36 ou posterior", "Koru Code benötigt Git 2.36 oder neuer", "Koru Code nécessite Git 2.36 ou une version ultérieure", "يتطلب Koru Code إصدار Git 2.36 أو أحدث", "Koru Code 需要 Git 2.36 或更高版本", "Koru Code には Git 2.36 以降が必要です"],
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
}

/// Look up a Koru Code string in `lang`. Never allocates and never falls back.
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
