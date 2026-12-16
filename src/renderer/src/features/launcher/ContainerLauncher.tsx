import { useRef } from "react";
import type { AppSettings } from "../../../../shared/contracts";
import type { ContainerTarget } from "../../../../shared/containerTargets";
import { UiIcon } from "../../components/UiIcon";
import { t } from "../../lib/i18n";
import { useModalFocus } from "../../lib/useModalFocus";
import { ContainerTargetSettings } from "../settings/ContainerTargetSettings";

export default function ContainerLauncher({ settings, onChange, onLaunch, onContinue, onClose }: {
  settings: AppSettings;
  onChange(patch: Partial<AppSettings>): Promise<void>;
  onLaunch(target: ContainerTarget): Promise<void>;
  onContinue(target: ContainerTarget): void;
  onClose(): void;
}): React.JSX.Element {
  const dialog = useRef<HTMLElement>(null);
  useModalFocus(dialog, true);
  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={(event) => {
      if (event.target === event.currentTarget) onClose();
    }}>
      <section ref={dialog} className="launch-dialog container-launcher" role="dialog" aria-modal="true"
        aria-labelledby="container-launcher-title" tabIndex={-1} onKeyDown={(event) => {
          if (event.key !== "Escape" || event.defaultPrevented) return;
          event.preventDefault();
          event.stopPropagation();
          onClose();
        }}>
        <header className="dialog-header">
          <h2 id="container-launcher-title">OpenShell · Podman</h2>
          <button type="button" className="launch-dialog__close" aria-label={t(settings.locale, "close")} onClick={onClose}>
            <UiIcon name="close" size={18} />
          </button>
        </header>
        <p>{settings.locale === "ru"
          ? "Выберите профиль или свяжите контейнер с агентом. Если контейнер остановлен, CanvasTTY сначала запустит его."
          : "Choose a profile or pair a container with an agent. Launching a profile starts the container if it is stopped."}</p>
        <ContainerTargetSettings settings={settings} onChange={onChange} onLaunch={onLaunch} onContinue={onContinue} />
      </section>
    </div>
  );
}
