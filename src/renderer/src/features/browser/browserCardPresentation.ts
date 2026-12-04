import type {
  BrowserCanvasFreezeFrameEvent,
  BrowserCardOcclusion,
  BrowserTabSnapshot,
  BrowserViewportSurface
} from "../../../../shared/contracts.ts";

interface BrowserCardPresentationInput {
  tab: Pick<BrowserTabSnapshot, "id" | "documentRevision" | "loading"> | null;
  frame: BrowserCanvasFreezeFrameEvent | null;
  surface: BrowserViewportSurface;
  viewportGeneration: number;
  cardOcclusion?: BrowserCardOcclusion;
}

type BrowserCardPresentation =
  | { kind: "live" | "placeholder" | "covered"; dataUrl: null }
  | { kind: "snapshot"; dataUrl: string };

export function browserCardPresentation(input: BrowserCardPresentationInput): BrowserCardPresentation {
  const { tab, frame, surface, cardOcclusion, viewportGeneration } = input;
  if (cardOcclusion === "full") return { kind: "covered", dataUrl: null };
  const tabFrame = tab && frame?.tabId === tab.id ? frame : null;
  if (surface === "native" && cardOcclusion !== "partial" && !tabFrame?.active) {
    return { kind: "live", dataUrl: null };
  }
  if (tab && !tab.loading && tabFrame?.dataUrl && tabFrame.documentRevision === tab.documentRevision
    && (tabFrame.pinnedSource || tabFrame.frameViewportGeneration === viewportGeneration)) {
    return { kind: "snapshot", dataUrl: tabFrame.dataUrl };
  }
  return { kind: "placeholder", dataUrl: null };
}
