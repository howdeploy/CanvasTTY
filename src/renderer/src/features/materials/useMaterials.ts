import { useCallback, useEffect, useMemo, useState } from "react";
import type {
  CanvasMaterial,
  MaterialRemark,
  MaterialResult,
  MaterialsAddResult,
  MaterialsSnapshot,
  MaterialVersionResult,
  Point,
  RemarkDraft,
  RemarkPatch,
  RemarkResult,
  SessionBounds
} from "../../../../shared/contracts.ts";
import { acceptMaterialsSnapshot, EMPTY_MATERIALS_SNAPSHOT, withPendingBounds } from "./materialSnapshot";

export interface MaterialsController {
  materials: CanvasMaterial[];
  remarks: MaterialRemark[];
  snapshot: MaterialsSnapshot;
  addFiles(files: File[], point: Point): Promise<MaterialsAddResult>;
  pick(point: Point): Promise<MaterialsAddResult>;
  paste(point: Point): Promise<MaterialsAddResult>;
  setBounds(id: string, bounds: SessionBounds): void;
  setBoundsBatch(entries: { id: string; bounds: SessionBounds }[]): void;
  remove(id: string): Promise<void>;
  reveal(id: string): Promise<void>;
  relink(id: string): Promise<MaterialResult>;
  acceptMove(id: string): Promise<MaterialResult>;
  pinVersion(id: string): Promise<MaterialVersionResult>;
  addRemark(draft: RemarkDraft): Promise<RemarkResult>;
  updateRemark(id: string, patch: RemarkPatch): Promise<RemarkResult>;
  deleteRemark(id: string): Promise<void>;
}

export function useMaterials(workspaceId?: string): MaterialsController {
  // Revision counters and optimistic moves belong to one document.
  const [state, setState] = useState({ workspaceId, snapshot: EMPTY_MATERIALS_SNAPSHOT });
  const snapshot = state.workspaceId === workspaceId ? state.snapshot : EMPTY_MATERIALS_SNAPSHOT;
  const pendingBounds = useMemo(() => new Map<string, SessionBounds>(), [workspaceId]);

  useEffect(() => {
    let active = true;
    const apply = (next: MaterialsSnapshot): void => {
      if (active) setState((current) => ({
        workspaceId,
        snapshot: current.workspaceId === workspaceId ? acceptMaterialsSnapshot(current.snapshot, next) : next
      }));
    };
    const unsubscribe = window.canvasTTY.materials.onChanged(apply);
    void window.canvasTTY.materials.snapshot().then(apply).catch(() => undefined);
    return () => {
      active = false;
      unsubscribe();
    };
  }, [workspaceId]);

  const materials = useMemo(
    () => withPendingBounds(snapshot.materials, pendingBounds),
    [snapshot, pendingBounds]
  );

  const setBounds = useCallback((id: string, bounds: SessionBounds): void => {
    pendingBounds.set(id, { position: { ...bounds.position }, size: { ...bounds.size } });
    setState((current) => ({ ...current, snapshot: { ...current.snapshot } }));
    window.canvasTTY.materials.setBounds(id, bounds);
  }, [pendingBounds]);

  const setBoundsBatch = useCallback((entries: { id: string; bounds: SessionBounds }[]): void => {
    for (const entry of entries) {
      pendingBounds.set(entry.id, { position: { ...entry.bounds.position }, size: { ...entry.bounds.size } });
    }
    setState((current) => ({ ...current, snapshot: { ...current.snapshot } }));
    window.canvasTTY.materials.setBoundsBatch(entries);
  }, [pendingBounds]);

  return useMemo(() => ({
    materials,
    remarks: snapshot.remarks,
    snapshot,
    addFiles: (files, point) => window.canvasTTY.materials.addFiles(files, point),
    pick: (point) => window.canvasTTY.materials.pick(point),
    paste: (point) => window.canvasTTY.materials.paste(point),
    setBounds,
    setBoundsBatch,
    remove: (id) => window.canvasTTY.materials.remove(id),
    reveal: (id) => window.canvasTTY.materials.reveal(id),
    relink: (id) => window.canvasTTY.materials.relink(id),
    acceptMove: (id) => window.canvasTTY.materials.acceptMove(id),
    pinVersion: (id) => window.canvasTTY.materials.pinVersion(id),
    addRemark: (draft) => window.canvasTTY.materials.addRemark(draft),
    updateRemark: (id, patch) => window.canvasTTY.materials.updateRemark(id, patch),
    deleteRemark: (id) => window.canvasTTY.materials.deleteRemark(id)
  }), [materials, setBounds, setBoundsBatch, snapshot]);
}
