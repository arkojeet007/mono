// SPDX-License-Identifier: MPL-2.0

//! The words of the Koru Agent's menu beside the clock, in all eight supported
//! languages.
//!
//! Each row has exactly eight strings in [`Lang::ALL`] order:
//! English, Spanish, Brazilian Portuguese, German, French, Arabic,
//! Simplified Chinese, Japanese. A `{}` is filled with [`crate::fill`].

use crate::Lang;

macro_rules! catalog {
    ($($key:ident => $row:expr),+ $(,)?) => {
        /// A word or line of the Koru Agent's menu.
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
    OpenLauncher => ["Open Launcher", "Abrir el lanzador", "Abrir o lançador", "Launcher öffnen", "Ouvrir le lanceur", "فتح المشغّل", "打开启动器", "ランチャーを開く"],
    OpenLauncherNoShortcut => ["Open Launcher (no global shortcut)", "Abrir el lanzador (sin atajo global)", "Abrir o lançador (sem atalho global)", "Launcher öffnen (kein globales Tastenkürzel)", "Ouvrir le lanceur (aucun raccourci global)", "فتح المشغّل (لا يوجد اختصار عام)", "打开启动器（无全局快捷键）", "ランチャーを開く（グローバルショートカットなし）"],
    OpenKoru => ["Open Koru", "Abrir Koru", "Abrir o Koru", "Koru öffnen", "Ouvrir Koru", "فتح Koru", "打开 Koru", "Koru を開く"],
    Workspaces => ["Workspaces", "Espacios de trabajo", "Espaços de trabalho", "Arbeitsbereiche", "Espaces de travail", "مساحات العمل", "工作区", "ワークスペース"],
    NewWindow => ["New window", "Nueva ventana", "Nova janela", "Neues Fenster", "Nouvelle fenêtre", "نافذة جديدة", "新窗口", "新しいウィンドウ"],
    Voice => ["Voice", "Voz", "Voz", "Sprache", "Voix", "الصوت", "语音", "音声"],
    VoiceNotSetUp => ["Not set up — needs a local download", "Sin configurar: necesita una descarga local", "Não configurada — precisa de um download local", "Nicht eingerichtet – braucht einen lokalen Download", "Non configurée — nécessite un téléchargement local", "غير مُعدّ — يحتاج إلى تنزيل محلي", "未设置 — 需要本地下载", "未設定 — ローカルへのダウンロードが必要"],
    VoiceNotSetUpSize => ["Not set up — {} MB local download", "Sin configurar: descarga local de {} MB", "Não configurada — download local de {} MB", "Nicht eingerichtet – lokaler Download von {} MB", "Non configurée — téléchargement local de {} Mo", "غير مُعدّ — تنزيل محلي بحجم \u{2068}{}\u{2069} ميغابايت", "未设置 — 本地下载 {} MB", "未設定 — ローカルに {} MB をダウンロード"],
    VoiceDownloading => ["Downloading… {}%", "Descargando… {} %", "Baixando… {}%", "Wird heruntergeladen… {} %", "Téléchargement… {} %", "جارٍ التنزيل… \u{2068}{}\u{2069}٪", "正在下载… {}%", "ダウンロード中… {}%"],
    VoiceReady => ["Ready", "Lista", "Pronta", "Bereit", "Prête", "جاهز", "就绪", "準備完了"],
    VoiceInMemory => ["in memory", "en memoria", "na memória", "im Speicher", "en mémoire", "في الذاكرة", "已载入内存", "メモリ内"],
    VoiceCompact => ["Compact", "Compacto", "Compacto", "Kompakt", "Compact", "مضغوط", "紧凑", "コンパクト"],
    VoiceHighAccuracy => ["High accuracy", "Alta precisión", "Alta precisão", "Hohe Genauigkeit", "Haute précision", "دقة عالية", "高精度", "高精度"],
    VoiceShortcut => ["Shortcut: {}", "Atajo: {}", "Atalho: {}", "Tastenkürzel: {}", "Raccourci : {}", "الاختصار: \u{2068}{}\u{2069}", "快捷键：{}", "ショートカット: {}"],
    VoiceSetUp => ["Set up Voice…", "Configurar la voz…", "Configurar a voz…", "Sprache einrichten…", "Configurer la voix…", "إعداد الصوت…", "设置语音…", "音声を設定…"],
    VoiceShowDownload => ["Show the download", "Mostrar la descarga", "Mostrar o download", "Download anzeigen", "Afficher le téléchargement", "إظهار التنزيل", "显示下载", "ダウンロードを表示"],
    VoiceStart => ["Start dictation", "Iniciar dictado", "Iniciar ditado", "Diktat starten", "Démarrer la dictée", "بدء الإملاء", "开始听写", "音声入力を開始"],
    VoiceSettings => ["Voice settings…", "Ajustes de voz…", "Configurações de voz…", "Spracheinstellungen…", "Réglages de la voix…", "إعدادات الصوت…", "语音设置…", "音声設定…"],
    VoiceStarting => ["Starting…", "Iniciando…", "Iniciando…", "Wird gestartet…", "Démarrage…", "جارٍ البدء…", "正在启动…", "開始中…"],
    VoiceListening => ["Listening…", "Escuchando…", "Ouvindo…", "Hört zu…", "Écoute…", "جارٍ الاستماع…", "正在聆听…", "聞き取り中…"],
    VoiceFinishing => ["Finishing…", "Terminando…", "Finalizando…", "Wird abgeschlossen…", "Finalisation…", "جارٍ الإنهاء…", "正在完成…", "仕上げ中…"],
    VoiceSwitchedOff => ["Voice is switched off on this installation", "La voz está desactivada en esta instalación", "A voz está desativada nesta instalação", "Sprache ist in dieser Installation ausgeschaltet", "La voix est désactivée sur cette installation", "الصوت متوقف في هذا التثبيت", "此安装已关闭语音", "このインストールでは音声がオフです"],
    Microphone => ["Microphone: {}", "Micrófono: {}", "Microfone: {}", "Mikrofon: {}", "Microphone : {}", "الميكروفون: \u{2068}{}\u{2069}", "麦克风：{}", "マイク: {}"],
    SystemDefault => ["System default", "Predeterminado del sistema", "Padrão do sistema", "Systemstandard", "Par défaut du système", "افتراضي النظام", "系统默认", "システムの既定"],
    NotConnected => ["{} (not connected)", "{} (no conectado)", "{} (não conectado)", "{} (nicht verbunden)", "{} (non connecté)", "\u{2068}{}\u{2069} (غير متصل)", "{}（未连接）", "{}（未接続）"],
    Advanced => ["Advanced", "Avanzado", "Avançado", "Erweitert", "Avancé", "متقدم", "高级", "詳細"],
    StoreRunning => ["Store · Running", "Store · En ejecución", "Store · Em execução", "Store · Läuft", "Store · En cours", "Store · قيد التشغيل", "Store · 运行中", "Store · 実行中"],
    StoreStopped => ["Store · Stopped", "Store · Detenido", "Store · Parado", "Store · Gestoppt", "Store · Arrêté", "Store · متوقف", "Store · 已停止", "Store · 停止"],
    StoreChecking => ["Store · Checking…", "Store · Comprobando…", "Store · Verificando…", "Store · Wird geprüft…", "Store · Vérification…", "Store · جارٍ التحقق…", "Store · 正在检查…", "Store · 確認中…"],
    StoreStats => ["Open store stats", "Abrir estadísticas del Store", "Abrir estatísticas do Store", "Store-Statistik öffnen", "Ouvrir les statistiques du Store", "فتح إحصاءات Store", "打开 Store 统计", "Store の統計を開く"],
    StoreBackup => ["Back up Store…", "Hacer copia de seguridad del Store…", "Fazer backup do Store…", "Store sichern…", "Sauvegarder le Store…", "نسخ Store احتياطيًا…", "备份 Store…", "Store をバックアップ…"],
    UseRelayWith => ["Use relay ({} · {})", "Usar relé ({} · {})", "Usar relay ({} · {})", "Relay verwenden ({} · {})", "Utiliser le relais ({} · {})", "استخدام المرحّل (\u{2068}{}\u{2069} · {})", "使用中继（{} · {}）", "リレーを使用（{} · {}）"],
    GatewayDocs => ["API Gateway docs", "Documentación del API Gateway", "Documentação do API Gateway", "API-Gateway-Dokumentation", "Documentation de l’API Gateway", "مستندات API Gateway", "API Gateway 文档", "API Gateway のドキュメント"],
    DataFolders => ["Data folders", "Carpetas de datos", "Pastas de dados", "Datenordner", "Dossiers de données", "مجلدات البيانات", "数据文件夹", "データフォルダー"],
    KoruRoot => ["Koru root", "Raíz de Koru", "Raiz do Koru", "Koru-Stammordner", "Racine de Koru", "جذر Koru", "Koru 根目录", "Koru のルート"],
    StoreFolder => ["Store folder", "Carpeta del Store", "Pasta do Store", "Store-Ordner", "Dossier du Store", "مجلد Store", "Store 文件夹", "Store フォルダー"],
    LocalData => ["Local data", "Datos locales", "Dados locais", "Lokale Daten", "Données locales", "البيانات المحلية", "本地数据", "ローカルデータ"],
    RemoteData => ["Remote data", "Datos remotos", "Dados remotos", "Entfernte Daten", "Données distantes", "البيانات البعيدة", "远程数据", "リモートデータ"],
    LinksThisBuild => ["koru:// links · This build", "Enlaces koru:// · Esta compilación", "Links koru:// · Esta compilação", "koru://-Links · Dieser Build", "Liens koru:// · Cette version", "روابط koru:// · هذا الإصدار", "koru:// 链接 · 此版本", "koru:// リンク · このビルド"],
    LinksNotRegistered => ["koru:// links · Not registered", "Enlaces koru:// · Sin registrar", "Links koru:// · Não registrados", "koru://-Links · Nicht registriert", "Liens koru:// · Non enregistrés", "روابط koru:// · غير مسجّلة", "koru:// 链接 · 未注册", "koru:// リンク · 未登録"],
    LinksOtherBuild => ["koru:// links · {}", "Enlaces koru:// · {}", "Links koru:// · {}", "koru://-Links · {}", "Liens koru:// · {}", "روابط koru:// · \u{2068}{}\u{2069}", "koru:// 链接 · {}", "koru:// リンク · {}"],
    LinksAnotherProgram => ["koru:// links · Another program", "Enlaces koru:// · Otro programa", "Links koru:// · Outro programa", "koru://-Links · Anderes Programm", "Liens koru:// · Un autre programme", "روابط koru:// · برنامج آخر", "koru:// 链接 · 其他程序", "koru:// リンク · 別のプログラム"],
    RegisterLinks => ["Register koru:// links", "Registrar enlaces koru://", "Registrar links koru://", "koru://-Links registrieren", "Enregistrer les liens koru://", "تسجيل روابط koru://", "注册 koru:// 链接", "koru:// リンクを登録"],
    UnregisterLinks => ["Unregister koru:// links", "Anular el registro de enlaces koru://", "Cancelar o registro de links koru://", "Registrierung der koru://-Links aufheben", "Désenregistrer les liens koru://", "إلغاء تسجيل روابط koru://", "取消注册 koru:// 链接", "koru:// リンクの登録を解除"],
    CheckForUpdates => ["Check for updates", "Buscar actualizaciones", "Verificar atualizações", "Nach Updates suchen", "Rechercher des mises à jour", "التحقق من التحديثات", "检查更新", "アップデートを確認"],
    SendFeedback => ["Send feedback", "Enviar comentarios", "Enviar feedback", "Feedback senden", "Envoyer un commentaire", "إرسال ملاحظات", "发送反馈", "フィードバックを送信"],
    Quit => ["Quit Koru Agent", "Salir de Koru Agent", "Sair do Koru Agent", "Koru Agent beenden", "Quitter Koru Agent", "إنهاء Koru Agent", "退出 Koru Agent", "Koru Agent を終了"],
}

/// Returns the menu's text for `key` in `lang`.
pub fn t(lang: Lang, key: Key) -> &'static str {
    ROWS[key as usize][lang as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_says_something_and_fills_what_english_fills() {
        for &key in Key::ALL {
            let wanted = t(Lang::En, key).matches("{}").count();
            for lang in Lang::ALL {
                let text = t(lang, key);
                assert!(!text.trim().is_empty(), "{key:?} in {lang:?}");
                assert_eq!(text.matches("{}").count(), wanted, "{key:?} in {lang:?}");
            }
        }
    }
}
