import { openHudDialog } from "../features/workspace/browserHudFocus";

interface ToastProps {
  message: string | null;
  /** An optional shortcut to the relevant settings. */
  action?: { label: string; run(): void } | null;
}

export function Toast({ message, action }: ToastProps): React.JSX.Element {
  return (
    <div className={`toast ${message ? "toast--visible" : ""}${message && action ? " toast--action" : ""}`} aria-hidden={action ? undefined : true}>
      {message}
      {message && action && <button className="toast__action" type="button"
        onClick={(event) => void openHudDialog(event.currentTarget, action.run)}>{action.label}</button>}
    </div>
  );
}
