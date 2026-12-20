// SPDX-License-Identifier: MPL-2.0
//! Account Pod preview strings in koru_i18n::Lang::ALL order.
use koru_i18n::Lang;

macro_rules! words {
    ($($key:ident => $row:expr),+ $(,)?) => {
        $(pub(crate) const $key: [&str; Lang::ALL.len()] = $row;)+
        #[cfg(test)]
        mod tests {
            use super::*;
            #[test]
            fn cloud_words_preserve_substitutions() {
                for row in [$($key),+] {
                    for value in row {
                        assert!(!value.trim().is_empty());
                        assert_eq!(value.matches("{}").count(), row[0].matches("{}").count());
                    }
                }
            }
        }
    }
}
pub(crate) fn word(row: &'static [&'static str; 8]) -> &'static str {
    row[crate::format::lang() as usize]
}
words! {
    RECONNECTING => ["Reconnecting to cloud…","Reconectando a la nube…","Reconectando à nuvem…","Cloud wird erneut verbunden…","Reconnexion au cloud…","جارٍ إعادة الاتصال بالسحابة…","正在重新连接云端…","クラウドに再接続中…"],
    POD_ONLINE => ["Online","En línea","Online","Online","En ligne","متصل","在线","オンライン"],
    POD_OFFLINE => ["Offline","Sin conexión","Offline","Offline","Hors ligne","غير متصل","离线","オフライン"],
    POD_HELD => ["On hold","En espera","Em espera","Gesperrt","En attente","معلّق","已暂停","保留中"],
    POD_FULL => ["Full","Lleno","Lotado","Voll","Complet","ممتلئ","已满","空きなし"],
    POD_UNAVAILABLE => ["Unavailable","No disponible","Indisponível","Nicht verfügbar","Indisponible","غير متاح","不可用","利用不可"],
    NO_DESKTOP => ["Desktop full","Escritorio lleno","Desktop lotado","Desktop belegt","Bureau complet","سطح المكتب ممتلئ","桌面已满","デスクトップ満員"],
    RETURN_READY => ["Ready to move local","Listo para mover aquí","Pronto para mover para cá","Bereit zum lokalen Verschieben","Prêt à déplacer ici","جاهز للنقل إلى هذا الجهاز","可以移回本机","この端末に戻せます"],
    PICK_POD => ["Select a Pod","Selecciona un Pod","Selecione um Pod","Pod auswählen","Choisir un Pod","اختر Pod","选择 Pod","Pod を選択"],
    NO_PODS => ["No Pods are available for this move.","No hay Pods disponibles para este traslado.","Nenhum Pod está disponível para esta transferência.","Für diesen Umzug ist kein Pod verfügbar.","Aucun Pod disponible pour ce transfert.","لا تتوفر أي Pods لهذا النقل.","没有可供此次迁移的 Pod。","移動先として利用できる Pod がありません。"],
    PODS_FAILED => ["Couldn’t load your Pods. Try again.","No se pudieron cargar tus Pods. Inténtalo de nuevo.","Não foi possível carregar os Pods. Tente novamente.","Pods konnten nicht geladen werden. Versuche es erneut.","Impossible de charger vos Pods. Réessayez.","تعذر تحميل Pods. حاول مرة أخرى.","无法加载你的 Pod。请重试。","Pod を読み込めませんでした。もう一度お試しください。"],
    SETUP => ["Set up Koru Cloud sync first","Configura la sincronización de Koru Cloud","Configure a sincronização do Koru Cloud","Koru Cloud-Sync einrichten","Configurer la synchronisation Koru Cloud","أعدّ مزامنة Koru Cloud أولًا","先设置 Koru Cloud 同步","Koru Cloud 同期を設定"],
    SETUP_BODY => ["Your Pod is linked to the account you use for Koru Cloud sync. Your bot stays on this device until you confirm the move.","Tu Pod está vinculado a la cuenta de sincronización de Koru Cloud. El bot se queda aquí hasta que confirmes el traslado.","Seu Pod usa a conta de sincronização do Koru Cloud. O bot fica aqui até você confirmar a transferência.","Dein Pod gehört zum Konto für Koru Cloud-Sync. Der Bot bleibt hier, bis du den Umzug bestätigst.","Le Pod utilise votre compte de synchronisation Koru Cloud. Le bot reste ici jusqu’à votre confirmation.","يرتبط الـ Pod بحساب مزامنة Koru Cloud. يبقى البوت هنا حتى تؤكد النقل.","Pod 关联到你的 Koru Cloud 同步账户。确认迁移前，机器人会留在此设备上。","Pod は Koru Cloud の同期アカウントに紐づきます。移動を確定するまでボットはこの端末に残ります。"],
    OPEN_SYNC => ["Open sync settings","Configurar sincronización","Abrir sincronização","Sync-Einstellungen","Réglages de synchro","فتح إعدادات المزامنة","打开同步设置","同期設定を開く"],
    ACCOUNT => ["Koru Cloud sync account","Cuenta de sincronización de Koru Cloud","Conta de sincronização do Koru Cloud","Konto für Koru Cloud-Sync","Compte de synchronisation Koru Cloud","حساب مزامنة Koru Cloud","Koru Cloud 同步账户","Koru Cloud 同期アカウント"],
    SIGNED_IN => ["Signed in to Koru Cloud","Sesión iniciada en Koru Cloud","Conectado ao Koru Cloud","Bei Koru Cloud angemeldet","Connecté à Koru Cloud","تم تسجيل الدخول إلى Koru Cloud","已登录 Koru Cloud","Koru Cloud にログイン中"],
    UNVERIFIED => ["Koru couldn’t verify the sync account. Try moving the bot again.","No se pudo verificar la cuenta. Vuelve a intentarlo.","Não foi possível verificar a conta. Tente novamente.","Sync-Konto konnte nicht geprüft werden. Bitte erneut versuchen.","Impossible de vérifier le compte. Réessayez.","تعذر التحقق من حساب المزامنة. أعد المحاولة.","无法验证同步账户。请重试。","同期アカウントを確認できません。もう一度お試しください。"],
    DESTINATION => ["Destination Pod","Pod de destino","Pod de destino","Ziel-Pod","Pod de destination","وجهة النقل","目标 Pod","移動先の Pod"],
    MOVE_TITLE => ["Move {} to the cloud?","¿Mover a {} a la nube?","Mover {} para a nuvem?","{} in die Cloud verschieben?","Déplacer {} vers le cloud ?","نقل {} إلى السحابة؟","将 {} 移至云端？","{} をクラウドに移動しますか？"],
    MOVE => ["Move {}","Mover a {}","Mover {}","{} verschieben","Déplacer {}","نقل {}","移动 {}","{} を移動"],
    MOVE_BOT => ["Move bot","Mover bot","Mover bot","Bot verschieben","Déplacer le bot","نقل البوت","移动机器人","ボットを移動"],
    SOURCE => ["From the {} workspace on this device.","Desde el espacio {} en este dispositivo.","Do espaço {} neste dispositivo.","Aus dem Arbeitsbereich {} auf diesem Gerät.","Depuis l’espace {} sur cet appareil.","من مساحة العمل {} على هذا الجهاز.","来自此设备上的 {} 工作区。","この端末のワークスペース {} から移動します。"],
    EFFECT => ["Routines and results move with your bot. Files stay here. Keep this PC online during the preview. Routines can use your subscription even with Koru closed.","Las rutinas y resultados se mueven con el bot. Los archivos se quedan aquí. Mantén el PC conectado. Las rutinas pueden usar tu suscripción con Koru cerrado.","Rotinas e resultados acompanham o bot. Arquivos ficam aqui. Mantenha o PC online. As rotinas podem usar sua assinatura com o Koru fechado.","Routinen und Ergebnisse ziehen mit. Dateien bleiben hier. Lass den PC online. Routinen können dein Abo auch bei geschlossenem Koru nutzen.","Les routines et résultats suivent le bot. Les fichiers restent ici. Gardez ce PC en ligne. Les routines peuvent utiliser votre abonnement même si Koru est fermé.","تنتقل الإجراءات والنتائج مع البوت. تبقى الملفات هنا. أبقِ الجهاز متصلًا. قد تستخدم الإجراءات اشتراكك حتى بعد إغلاق Koru.","例程和结果随机器人迁移，文件留在本机。预览期间请保持电脑联网。即使关闭 Koru，例程也可能使用你的订阅。","ルーチンと結果は移動し、ファイルは残ります。PC はオンラインのままにしてください。Koru を閉じてもルーチンはサブスクリプションを使用できます。"],
    TOOL_WARNING => ["Tools use this PC for chat only. Full access allows spending credits and making changes without asking.","Las herramientas de chat usan este PC. El acceso total permite gastar créditos y hacer cambios sin preguntar.","As ferramentas de chat usam este PC. O acesso total permite gastar créditos e fazer alterações sem perguntar.","Chat-Tools nutzen diesen PC. Vollzugriff erlaubt Änderungen und Verbrauch von Guthaben ohne Rückfrage.","Les outils de chat utilisent ce PC. L’accès complet autorise les dépenses de crédits et les modifications sans confirmation.","تستخدم أدوات الدردشة هذا الجهاز. يسمح الوصول الكامل بإنفاق الرصيد وإجراء تغييرات دون إذن إضافي.","聊天工具使用此电脑。完全访问允许直接消耗额度和进行更改。","チャット用ツールはこの PC を使います。フルアクセスでは確認なしにクレジットの消費や変更が可能です。"],
    FULL => ["All cloud desktops are in use.","Todos los escritorios están ocupados.","Todos os desktops estão em uso.","Alle Cloud-Desktops sind belegt.","Tous les bureaux sont occupés.","كل أسطح المكتب مشغولة.","云桌面已全部占用。","すべてのデスクトップが使用中です。"],
    MODE => ["Cloud mode","Modo en la nube","Modo na nuvem","Cloud-Modus","Mode cloud","وضع السحابة","云模式","クラウドモード"],
    LIGHT => ["Chat and Routines","Chat y rutinas","Chat e rotinas","Chat und Routinen","Chat et routines","الدردشة والإجراءات","聊天与例程","チャットとルーチン"],
    DESKTOP => ["Adds browser control","Incluye navegador","Inclui navegador","Mit Browsersteuerung","Contrôle du navigateur","يضيف التحكم بالمتصفح","可控制浏览器","ブラウザ操作も可能"],
    TOOLS => ["Tools from this PC","Herramientas de este PC","Ferramentas deste PC","Tools auf diesem PC","Outils de ce PC","أدوات هذا الجهاز","此电脑上的工具","この PC のツール"],
    NONE => ["None selected","Ninguna","Nenhuma","Keine Auswahl","Aucun","لا شيء","未选择","選択なし"],
    CLOUD => ["Move to cloud","Mover a la nube","Mover para a nuvem","In die Cloud","Vers le cloud","نقل إلى السحابة","移至云端","クラウドへ移動"],
    LOCAL => ["Move local","Mover aquí","Mover para cá","Hierher verschieben","Déplacer ici","نقل إلى هنا","移回本机","この端末に戻す"],
    LOCATION => ["Bot location","Ubicación del bot","Local do bot","Bot-Standort","Emplacement du bot","موقع البوت","机器人位置","ボットの場所"],
    CHECK => ["Checking connection…","Comprobando conexión…","Verificando conexão…","Prüfe Verbindung…","Vérification…","جارٍ التحقق…","正在检查连接…","接続を確認中…"],
    DISCONNECTED => ["Connection interrupted","Conexión interrumpida","Conexão interrompida","Verbindung unterbrochen","Connexion interrompue","انقطع الاتصال","连接中断","接続が切れました"],
    RUNNING_LIGHT => ["Running · Light mode","En ejecución · Light","Em execução · Light","Aktiv · Light","En cours · Light","قيد التشغيل · Light","运行中 · Light","稼働中 · Light"],
    RUNNING_DESKTOP => ["Running · Desktop mode","En ejecución · Desktop","Em execução · Desktop","Aktiv · Desktop","En cours · Desktop","قيد التشغيل · Desktop","运行中 · Desktop","稼働中 · Desktop"],
    LOCAL_VM => ["Local VM","VM local","VM local","Lokale VM","VM locale","آلة افتراضية محلية","本地虚拟机","ローカル VM"],
    REMOTE => ["Cloud computer","Equipo en la nube","Computador na nuvem","Cloud-Computer","Ordinateur cloud","حاسوب سحابي","云电脑","クラウド PC"],
}
