//! Android installation UI text for CanvasLink.

/// Pinned, owner-signed CanvasLink APK.
pub const APK: &str = "https://github.com/howdeploy/CanvasTTY/releases/download/canvaslink-v1.0.0/CanvasLink-1.0.0.apk";

const APK_SHA256: &str = "296eb6f1f848fa50231494f4e5b64f2eec879e864e22fac86593cc4ac4dda690";
const SIGNER_CERT_SHA256: &str = "4bdfa29b57e0d94488cd5a7af6ee6d687f3b9125f7fd094db4b2c6782ddb4357";
const GUIDE_URL: &str =
    "https://github.com/howdeploy/CanvasTTY/blob/v2.2.2/docs/canvaslink.md#connect";
const GUIDE_RU_URL: &str =
    "https://github.com/howdeploy/CanvasTTY/blob/v2.2.2/docs/canvaslink.ru.md";
const PLATFORM_TOOLS_URL: &str = "https://developer.android.com/tools/releases/platform-tools";

/// Returns the localized installation guide URL.
pub fn guide(english: bool) -> &'static str {
    if english { GUIDE_URL } else { GUIDE_RU_URL }
}

fn artifact() -> String {
    format!(
        "CanvasLink 1.0.0; Android 8+; io.nexcore.canvaslink; versionCode 100\nAPK: {apk}\nSHA-256: {sha256}\nSigning certificate SHA-256: {cert}",
        apk = APK,
        sha256 = APK_SHA256,
        cert = SIGNER_CERT_SHA256,
    )
}

/// Returns the installation prompt in Russian or English.
pub fn prompt(english: bool) -> String {
    let artifact = artifact();
    if english {
        format!(
            "Install CanvasLink on my Android over USB from this computer. Use CanvasTTY 1.8.3 or newer with Settings → CanvasLink.\n\n{artifact}\n\nUse ADB. If missing, install Google Android SDK Platform-Tools only from the official source: {platform_tools_url}. Run adb devices -l. If multiple devices are present, ask which one to use; specify adb -s SERIAL in every device command. For unauthorized status, ask me to approve the RSA dialog on Android; do not bypass it. The device owner enables USB debugging.\n\nDownload the exact APK above and verify its SHA-256 before installing. Stop on mismatch. If apksigner is available, also verify the signature and certificate fingerprint. Install with adb -s SERIAL install -r PATH_TO_APK, preserving data. Stop and explain incompatible signatures or version downgrade errors. Do not uninstall the existing app, clear data, or use bypass flags.\n\nAfter successful installation, launch adb -s SERIAL shell am start -n io.nexcore.canvaslink/.MainActivity and verify that the app started. Use the same local network and enable access under Settings → CanvasLink on the computer; select the computer in Android and enter the one-time code. USB is only needed for installation. Do not change the firewall, expose ports to the Internet, or restart CanvasTTY with active terminals. Do not send pairing codes or terminal contents to chat. Report installation results and remaining manual steps.\n\nGuide: {guide}",
            artifact = artifact,
            platform_tools_url = PLATFORM_TOOLS_URL,
            guide = GUIDE_URL,
        )
    } else {
        format!(
            "Установи CanvasLink на мой Android по USB с этого компьютера. Нужна CanvasTTY 1.8.3 или новее с разделом Settings → CanvasLink.\n\n{artifact}\n\nИспользуй ADB. Если его нет, установи Google Android SDK Platform-Tools только из официального источника: {platform_tools_url}. Выполни adb devices -l. Если устройств несколько, сначала уточни нужное; во всех командах указывай adb -s SERIAL. Если статус unauthorized, попроси меня подтвердить RSA-запрос на Android; не обходи его. USB-отладку включает владелец устройства.\n\nСкачай именно указанный APK и до установки проверь SHA-256. При несовпадении остановись. Если доступен apksigner, также проверь подпись и отпечаток сертификата. Установи через adb -s SERIAL install -r PATH_TO_APK, сохраняя данные. При несовместимой подписи или запрете понижения версии остановись и объясни причину. Не удаляй старое приложение, не очищай данные и не используй обходные флаги.\n\nПосле успешной установки открой adb -s SERIAL shell am start -n io.nexcore.canvaslink/.MainActivity. Проверь, что приложение запустилось. Для работы нужны одна локальная сеть и включённый доступ в Settings → CanvasLink на компьютере; затем компьютер выбирается в Android и вводится одноразовый код. USB нужен только для установки. Не меняй firewall и не открывай порты в Интернет, не перезапускай CanvasTTY с активными терминалами. Не отправляй код подключения или содержимое терминалов в чат. Сообщи результат установки и оставшиеся ручные шаги.\n\nИнструкция: {guide}",
            artifact = artifact,
            platform_tools_url = PLATFORM_TOOLS_URL,
            guide = GUIDE_RU_URL,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_contains_all(haystack: &str, needles: &[&str]) {
        for needle in needles {
            assert!(haystack.contains(needle), "missing {needle:?}");
        }
    }

    #[test]
    fn english_prompt_preserves_instructions_and_artifact_details() {
        let text = prompt(true);
        assert_contains_all(
            &text,
            &[
                "Install CanvasLink on my Android over USB from this computer.",
                "CanvasTTY 1.8.3 or newer",
                "Settings → CanvasLink",
                "CanvasLink 1.0.0; Android 8+; io.nexcore.canvaslink; versionCode 100",
                APK,
                APK_SHA256,
                SIGNER_CERT_SHA256,
                PLATFORM_TOOLS_URL,
                "only from the official source",
                "adb devices -l",
                "ask which one to use",
                "adb -s SERIAL in every device command",
                "unauthorized",
                "approve the RSA dialog on Android; do not bypass it",
                "device owner enables USB debugging",
                "Download the exact APK above and verify its SHA-256 before installing",
                "Stop on mismatch",
                "apksigner",
                "verify the signature and certificate fingerprint",
                "adb -s SERIAL install -r PATH_TO_APK, preserving data",
                "incompatible signatures or version downgrade errors",
                "Do not uninstall the existing app, clear data, or use bypass flags",
                "adb -s SERIAL shell am start -n io.nexcore.canvaslink/.MainActivity",
                "verify that the app started",
                "same local network",
                "one-time code",
                "USB is only needed for installation",
                "Do not change the firewall",
                "expose ports to the Internet",
                "restart CanvasTTY with active terminals",
                "Do not send pairing codes or terminal contents to chat",
                "Report installation results and remaining manual steps",
                GUIDE_URL,
            ],
        );
        assert!(!text.contains("Установи CanvasLink"));
        assert_eq!(guide(true), GUIDE_URL);
    }

    #[test]
    fn russian_prompt_preserves_instructions_and_artifact_details() {
        let text = prompt(false);
        assert_contains_all(
            &text,
            &[
                "Установи CanvasLink на мой Android по USB с этого компьютера.",
                "CanvasTTY 1.8.3 или новее",
                "Settings → CanvasLink",
                "CanvasLink 1.0.0; Android 8+; io.nexcore.canvaslink; versionCode 100",
                APK,
                APK_SHA256,
                SIGNER_CERT_SHA256,
                PLATFORM_TOOLS_URL,
                "только из официального источника",
                "adb devices -l",
                "сначала уточни нужное",
                "во всех командах указывай adb -s SERIAL",
                "unauthorized",
                "подтвердить RSA-запрос на Android; не обходи его",
                "USB-отладку включает владелец устройства",
                "Скачай именно указанный APK и до установки проверь SHA-256",
                "При несовпадении остановись",
                "apksigner",
                "проверь подпись и отпечаток сертификата",
                "adb -s SERIAL install -r PATH_TO_APK, сохраняя данные",
                "несовместимой подписи или запрете понижения версии остановись и объясни причину",
                "Не удаляй старое приложение, не очищай данные и не используй обходные флаги",
                "adb -s SERIAL shell am start -n io.nexcore.canvaslink/.MainActivity",
                "Проверь, что приложение запустилось",
                "одна локальная сеть",
                "одноразовый код",
                "USB нужен только для установки",
                "Не меняй firewall",
                "не открывай порты в Интернет",
                "не перезапускай CanvasTTY с активными терминалами",
                "Не отправляй код подключения или содержимое терминалов в чат",
                "Сообщи результат установки и оставшиеся ручные шаги",
                GUIDE_RU_URL,
            ],
        );
        assert!(!text.contains("Install CanvasLink on my Android"));
        assert_eq!(guide(false), GUIDE_RU_URL);
    }

    #[test]
    fn apk_is_the_pinned_release() {
        assert_eq!(
            APK,
            "https://github.com/howdeploy/CanvasTTY/releases/download/canvaslink-v1.0.0/CanvasLink-1.0.0.apk"
        );
    }
}
