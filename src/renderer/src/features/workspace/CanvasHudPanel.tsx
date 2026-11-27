import { createContext, useCallback, useContext, useState, type CSSProperties, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { isLocalBrowserCanvasHudPanel, type BrowserCanvasHudPanelId } from "../../../../shared/browserCanvasHud";
import type { CanvasPointerNavigationController } from "./useCanvasPointerNavigation";

export const HudPointerNavigation = createContext<CanvasPointerNavigationController | null>(null);
export const hudContentForSlot = new WeakMap<HTMLElement, { id: BrowserCanvasHudPanelId; host: HTMLDivElement }>();

interface HudPanelProps {
  id: BrowserCanvasHudPanelId;
  children: ReactNode;
  placement?: HTMLElement | null;
  style?: CSSProperties;
  hidden?: boolean;
  tabStop?: boolean;
}

/** Move the portal's actual container between documents. The React component and its state stay mounted. */
export function CanvasHudPanel({ id, children, placement, style, hidden, tabStop = true }: HudPanelProps): React.JSX.Element | null {
  const [host] = useState(() => {
    const node = document.createElement("div");
    node.className = "canvas-hud-host";
    return node;
  });
  const bindSlot = useCallback((slot: HTMLDivElement | null) => {
    if (slot) {
      hudContentForSlot.set(slot, { id, host });
      // Only the titlebar falls outside Duo's capture crop. Keep other local panels in their own views.
      if (!host.isConnected && (id === "titlebar" || !isLocalBrowserCanvasHudPanel(id))) slot.append(host);
    }
  }, [host, id]);
  const navigation = useContext(HudPointerNavigation);
  if (placement === null) return null;
  const slot = <div data-browser-hud-slot={id} data-hud-tab-stop={tabStop ? undefined : "false"}
    ref={bindSlot} hidden={hidden} style={style} />;
  return <>
    {placement ? createPortal(slot, placement) : slot}
    {createPortal(<div className="canvas-hud-content"
      onPointerDownCapture={navigation?.handleHudPointerDown}
      onPointerMove={navigation?.handleHudPointerMove}
      onPointerUp={navigation?.handlePointerEnd}
      onPointerCancel={navigation?.handlePointerCancel}
      onClickCapture={navigation?.handleClickCapture}
      onAuxClickCapture={navigation?.handleAuxClickCapture}
    >{children}</div>, host)}
  </>;
}
