import { Suspense, lazy, useEffect, useMemo, useRef, useState } from "react";
import type {
  FileEntry,
  FileLocation,
  FileRootDescriptor,
  LocaleId,
  Point,
  SessionBounds
} from "../../../../shared/contracts";
import { FILE_CARD_MIN_SIZE, FILE_CARD_MAX_SIZE } from "../../../../shared/contracts";
import type { DuoSharedFolder } from "../../../../shared/canvasDuo";
import { UiIcon } from "../../components/UiIcon";
import { t } from "../../lib/i18n";
import { boundsChanged, filesLayerId, isGroupDragCapture } from "../workspace/canvasSelectionGesture";
import { filesCanvasWidgetId } from "../workspace/canvasWidgetFocus";
import { snapMove, snapResize, type ResizeDirection } from "../workspace/snap";
import { buildFileTree, flattenFileTree, type FileTreeNode } from "./fileTree";
import { resolveActiveFileRead, type FileReadBinding } from "./fileViewer";

// The rich renderers pull in react-markdown / rehype / lowlight. Lazy-load them
// so their weight stays out of the app's static import graph (see
// tests/renderer-bundle-splitting.test.mjs) and is only fetched when a rich file
// is actually opened.
const MarkdownView = lazy(() => import("./MarkdownView").then((module) => ({ default: module.MarkdownView })));
const CodeView = lazy(() => import("./CodeView").then((module) => ({ default: module.CodeView })));

/**
 * The Files card is strictly presentational: every piece of data and every
 * action arrives through props. IPC, tree loading, root registration, search,
 * and persistence are owned by the parent (WorkspaceCanvas / App).
 */
export interface FileBrowserCardProps {
  /** Stable identity; the card renders `data-canvas-layer-id="files:<cardId>"`. */
  cardId: string;
  bounds: SessionBounds;
  /** Opaque root handle; null means the card still needs a root selected. */
  root: FileRootDescriptor | null;
  /** When set (Duo scoped mode), restricts navigation strictly to these host-shared folders. */
  sharedFolders?: readonly DuoSharedFolder[];
  /** Root directory listing. */
  entries: readonly FileEntry[];
  /** Loaded child listings keyed by directory relative path. */
  childrenByDirectory?: Readonly<Record<string, readonly FileEntry[]>>;
  /** Relative paths of expanded tree folders. */
  expandedFolders: readonly string[];
  /** Relative path of the file shown in the viewer, or null. */
  activeFile: string | null;
  /**
   * Read result together with the relative path it was read for. Content is
   * shown only when `readResult.relativePath === activeFile`; any mismatch (a
   * read still in flight for a newly selected file) renders loading instead.
   */
  readResult: FileReadBinding | null;
  /** True while a listing, read, or search is in flight. */
  loading: boolean;
  /** Error text for the last failed operation, or null. */
  error: string | null;
  /** True when a restored root can no longer be read. */
  rootUnavailable: boolean;
  quickOpenQuery: string;
  quickOpenResults: readonly string[];
  /** Increments when the parent requests focus for this card's quick-open input. */
  quickOpenFocusRequest?: number;
  locale: LocaleId;
  zoom: number;
  stackIndex: number;
  snapEnabled: boolean;
  getSnapTargets(): readonly SessionBounds[];
  onChooseFolder(): void;
  onOpenDirectory(relativePath: string): void;
  onOpenFile(relativePath: string): void;
  onNavigateFolder?(path: string): void;
  onPlaceFile?(relativePath: string): void;
  onQuickOpen(query: string): void;
  onChangeBounds(bounds: SessionBounds): void;
  onClose(): void;
  /** Opens a link from a rendered markdown file. */
  onOpenLink?: (href: string) => void;
  /** True while this card is part of the marquee selection. */
  groupSelected?: boolean;
}

interface DragState {
  pointerId: number;
  startClient: Point;
  startBounds: SessionBounds;
  snapTargets: readonly SessionBounds[];
}

interface ResizeState extends DragState {
  direction: ResizeDirection;
}

const RESIZE_DIRECTIONS: ResizeDirection[] = ["n", "ne", "e", "se", "s", "sw", "w", "nw"];
const EMPTY_CHILDREN: Readonly<Record<string, readonly FileEntry[]>> = {};

function normalizeSlashPath(value: string): string {
  const unified = value.replace(/\\/gu, "/");
  if (unified.length > 1 && !/^[a-z]:\/$/iu.test(unified)) {
    return unified.replace(/\/+$/u, "");
  }
  return unified;
}

function isInsideFolder(rootPath: string, candidatePath: string): boolean {
  const root = normalizeSlashPath(rootPath);
  const candidate = normalizeSlashPath(candidatePath);
  const caseInsensitive = /^[a-z]:\//iu.test(root) || /^[a-z]:\//iu.test(candidate);
  const r = caseInsensitive ? root.toLowerCase() : root;
  const c = caseInsensitive ? candidate.toLowerCase() : candidate;
  if (c === r) return true;
  const prefix = r.endsWith("/") ? r : `${r}/`;
  return c.startsWith(prefix);
}

function parentFolderPath(current: string): string {
  const trimmed = current.replace(/[\\/]+$/u, "");
  if (!trimmed) return "";
  const slash = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  if (slash < 0) return "";
  const parent = trimmed.slice(0, slash);
  if (/^[a-z]:$/iu.test(parent)) return `${parent}/`;
  return parent || "/";
}

export function FileBrowserCard({
  cardId,
  bounds,
  root,
  sharedFolders,
  entries,
  childrenByDirectory = EMPTY_CHILDREN,
  expandedFolders,
  activeFile,
  readResult,
  loading,
  error,
  rootUnavailable,
  quickOpenQuery,
  quickOpenResults,
  quickOpenFocusRequest = 0,
  locale,
  zoom,
  stackIndex,
  snapEnabled,
  getSnapTargets,
  onChooseFolder,
  onOpenDirectory,
  onOpenFile,
  onNavigateFolder,
  onPlaceFile,
  onQuickOpen,
  onChangeBounds,
  onClose,
  onOpenLink = () => {},
  groupSelected = false
}: FileBrowserCardProps): React.JSX.Element {
  const dragState = useRef<DragState | null>(null);
  const resizeState = useRef<ResizeState | null>(null);
  const quickOpenInput = useRef<HTMLInputElement>(null);
  const [locations, setLocations] = useState<FileLocation[]>([]);
  const [currentPath, setCurrentPath] = useState(root?.folderPath ?? "");
  const [pathDraft, setPathDraft] = useState(root?.folderPath ?? "");
  const [pathError, setPathError] = useState<string | null>(null);
  const [fileMenu, setFileMenu] = useState<{ path: string; x: number; y: number } | null>(null);
  const [mediaError, setMediaError] = useState(false);
  const ru = locale === "ru";
  const scoped = sharedFolders !== undefined;

  useEffect(() => {
    if (scoped) return;
    let active = true;
    void window.canvasTTY.files.locations?.().then(items => {
      if (active) setLocations(items);
    }).catch(() => undefined);
    return () => { active = false; };
  }, [scoped]);

  useEffect(() => {
    let active = true;
    const path = root?.folderPath ?? "";
    setCurrentPath(path);
    setPathDraft(path);
    setPathError(null);
    setFileMenu(null);
    if (root && !path) {
      void window.canvasTTY.files.resolvePath(root.rootId, "").then(value => {
        if (active) {
          setCurrentPath(value);
          setPathDraft(value);
        }
      }).catch(() => undefined);
    }
    return () => { active = false; };
  }, [root?.rootId, root?.folderPath]);

  useEffect(() => {
    if (!fileMenu) return;
    const dismiss = (event: PointerEvent): void => {
      if (!(event.target instanceof Element) || !event.target.closest(".file-browser-card__context")) {
        setFileMenu(null);
      }
    };
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [fileMenu]);

  useEffect(() => setMediaError(false), [activeFile, root?.rootId]);

  const places: FileLocation[] = useMemo(() => {
    if (!scoped) return locations;
    return sharedFolders.map((folder, index) => ({
      label: folder.label,
      path: folder.path,
      kind: index === 0 ? "home" : "disk"
    }));
  }, [scoped, sharedFolders, locations]);

  const isPathPermitted = (candidate: string): boolean => {
    if (!scoped) return true;
    return sharedFolders.some(folder => isInsideFolder(folder.path, candidate));
  };

  const parentPath = currentPath ? parentFolderPath(currentPath) : "";
  const canGoUp = Boolean(
    currentPath
    && parentPath
    && normalizeSlashPath(parentPath) !== normalizeSlashPath(currentPath)
    && isPathPermitted(parentPath)
  );

  const navigateSafe = (target: string): void => {
    const trimmed = target.trim();
    if (!trimmed) return;
    if (!isPathPermitted(trimmed)) {
      setPathError(ru ? "Доступны только папки, выбранные хостом" : "Only host-shared folders are accessible");
      return;
    }
    setPathError(null);
    onNavigateFolder?.(trimmed);
  };

  const initialBounds = constrainFileBrowserResize({ position: bounds.position, size: bounds.size }, "se");
  const [position, setPosition] = useState(initialBounds.position);
  const [size, setSize] = useState(initialBounds.size);
  const liveBounds = useRef<SessionBounds>(initialBounds);
  const deferredBounds = useRef<SessionBounds | null>(null);
  const summaryMode = zoom < 0.5;
  const summaryScale = summaryMode ? Math.min(2.5, Math.max(1, 0.5 / zoom)) : 1;

  const tree: FileTreeNode[] = useMemo(
    () => buildFileTree(entries, childrenByDirectory),
    [childrenByDirectory, entries]
  );
  const rows = useMemo(
    () => flattenFileTree(tree, expandedFolders),
    [expandedFolders, tree]
  );
  const viewer = resolveActiveFileRead(activeFile, readResult);
  const activeName = activeFile ? basename(activeFile) : null;
  const treeTitle = root?.label ?? t(locale, "files");
  const headerDetail = activeName ?? (currentPath || (root ? t(locale, "filesNoFile") : t(locale, "filesSelectRoot")));
  const trimmedQuery = quickOpenQuery.trim();
  const unsupportedText = viewer?.kind === "unsupported"
    ? unsupportedReasonText(locale, viewer.reason)
    : "";
  const textContent = viewer?.kind === "text" ? viewer.content : null;
  const textRenderKind = viewer?.kind === "text" ? viewer.renderKind : null;
  const textLanguage = viewer?.kind === "text" ? viewer.language : null;
  const textRichDisabled = viewer?.kind === "text" ? viewer.richDisabled : false;
  const richView = useMemo(() => {
    if (textContent === null || textRichDisabled) return null;
    if (textRenderKind === "markdown") return <MarkdownView content={textContent} onOpenLink={onOpenLink} />;
    if (textRenderKind === "code") return <CodeView content={textContent} language={textLanguage} />;
    return null;
  }, [textContent, textRenderKind, textLanguage, textRichDisabled, onOpenLink]);

  useEffect(() => {
    const next = constrainFileBrowserResize({ position: bounds.position, size: bounds.size }, "se");
    if (dragState.current || resizeState.current) {
      deferredBounds.current = next;
      return;
    }
    deferredBounds.current = null;
    liveBounds.current = next;
    setPosition(next.position);
    setSize(next.size);
  }, [bounds]);

  useEffect(() => {
    if (quickOpenFocusRequest > 0) quickOpenInput.current?.focus();
  }, [quickOpenFocusRequest]);

  const applyBounds = (next: SessionBounds): void => {
    liveBounds.current = next;
    setPosition(next.position);
    setSize(next.size);
  };

  const reconcileDeferredBounds = (): void => {
    if (dragState.current || resizeState.current || !deferredBounds.current) return;
    const next = deferredBounds.current;
    deferredBounds.current = null;
    applyBounds(next);
  };

  const finishGesture = (startBounds: SessionBounds): void => {
    if (boundsChanged(startBounds, liveBounds.current)) {
      deferredBounds.current = null;
      onChangeBounds(liveBounds.current);
    } else if (deferredBounds.current) {
      reconcileDeferredBounds();
    } else {
      onChangeBounds(liveBounds.current);
    }
  };

  const startDrag = (event: React.PointerEvent<HTMLElement>): void => {
    if (event.button !== 0 || (event.target as HTMLElement).closest("button, input, [data-file-action]")) return;
    try { event.currentTarget.setPointerCapture(event.pointerId); } catch {}
    dragState.current = {
      pointerId: event.pointerId,
      startClient: { x: event.clientX, y: event.clientY },
      startBounds: liveBounds.current,
      snapTargets: snapEnabled ? getSnapTargets() : []
    };
  };

  const drag = (event: React.PointerEvent<HTMLElement>, final = false): void => {
    const state = dragState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    if (event.buttons === 0 && !final) return;
    if (event.clientX === state.startClient.x && event.clientY === state.startClient.y) {
      applyBounds(state.startBounds);
      return;
    }
    const rawPosition = {
      x: state.startBounds.position.x + (event.clientX - state.startClient.x) / zoom,
      y: state.startBounds.position.y + (event.clientY - state.startClient.y) / zoom
    };
    applyBounds({
      position: snapEnabled ? snapMove(rawPosition, state.startBounds.size, state.snapTargets) : rawPosition,
      size: state.startBounds.size
    });
  };

  const endDrag = (event: React.PointerEvent<HTMLElement>): void => {
    const state = dragState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    if (event.type === "pointercancel") {
      cancelDrag(event);
      return;
    }
    drag(event, true);
    dragState.current = null;
    finishGesture(state.startBounds);
  };

  const cancelDrag = (event?: React.PointerEvent<HTMLElement>): void => {
    const state = dragState.current;
    if (!state || (event && state.pointerId !== event.pointerId)) return;
    dragState.current = null;
    if (isGroupDragCapture(event)) {
      const restore = deferredBounds.current ?? state.startBounds;
      deferredBounds.current = null;
      applyBounds(restore);
      return;
    }
    if (boundsChanged(state.startBounds, liveBounds.current)) {
      deferredBounds.current = null;
      onChangeBounds(liveBounds.current);
      return;
    }
    reconcileDeferredBounds();
  };

  const cancelResize = (event?: React.PointerEvent<HTMLDivElement>): void => {
    const state = resizeState.current;
    if (!state || (event && state.pointerId !== event.pointerId)) return;
    resizeState.current = null;
    if (boundsChanged(state.startBounds, liveBounds.current)) {
      deferredBounds.current = null;
      onChangeBounds(liveBounds.current);
      return;
    }
    reconcileDeferredBounds();
  };

  const startResize = (event: React.PointerEvent<HTMLDivElement>, direction: ResizeDirection): void => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    try { event.currentTarget.setPointerCapture(event.pointerId); } catch {}
    resizeState.current = {
      pointerId: event.pointerId,
      direction,
      startClient: { x: event.clientX, y: event.clientY },
      startBounds: liveBounds.current,
      snapTargets: snapEnabled ? getSnapTargets() : []
    };
  };

  const resize = (event: React.PointerEvent<HTMLDivElement>, final = false): void => {
    const state = resizeState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    if (event.buttons === 0 && !final) return;
    if (event.clientX === state.startClient.x && event.clientY === state.startClient.y) {
      applyBounds(state.startBounds);
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    const deltaX = (event.clientX - state.startClient.x) / zoom;
    const deltaY = (event.clientY - state.startClient.y) / zoom;
    const raw: SessionBounds = {
      position: {
        x: state.startBounds.position.x + (state.direction.includes("w") ? deltaX : 0),
        y: state.startBounds.position.y + (state.direction.includes("n") ? deltaY : 0)
      },
      size: {
        width: state.startBounds.size.width
          + (state.direction.includes("e") ? deltaX : 0)
          - (state.direction.includes("w") ? deltaX : 0),
        height: state.startBounds.size.height
          + (state.direction.includes("s") ? deltaY : 0)
          - (state.direction.includes("n") ? deltaY : 0)
      }
    };
    const constrained = constrainFileBrowserResize(raw, state.direction);
    applyBounds(snapEnabled ? snapResize(constrained, state.direction, state.snapTargets, {
      min: FILE_CARD_MIN_SIZE, max: FILE_CARD_MAX_SIZE
    }) : constrained);
  };

  const endResize = (event: React.PointerEvent<HTMLDivElement>): void => {
    const state = resizeState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.type === "pointercancel") {
      cancelResize(event);
      return;
    }
    resize(event, true);
    resizeState.current = null;
    finishGesture(state.startBounds);
  };

  const effectiveError = pathError ?? error;

  return (
    <article
      className={`file-browser-card ${summaryMode ? "file-browser-card--summary" : ""} ${groupSelected ? "file-browser-card--selected" : ""}`}
      data-interactive="true"
      data-canvas-layer-id={filesLayerId(cardId)}
      data-canvas-widget-id={filesCanvasWidgetId(cardId)}
      data-canvas-widget-focusable="true"
      data-file-card-id={cardId}
      data-wheel-owner={summaryMode ? undefined : "local"}
      style={{
        width: size.width,
        height: size.height,
        zIndex: stackIndex,
        transform: `translate(${position.x}px, ${position.y}px)`,
        "--summary-scale": summaryScale,
        "--summary-content-width": `${Math.max(0, (size.width - 48) / summaryScale)}px`
      } as React.CSSProperties}
    >
      <header
        className="file-browser-card__header"
        onPointerDown={startDrag}
        onPointerMove={drag}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
        onLostPointerCapture={cancelDrag}
      >
        <span className="file-browser-card__title">
          <span className="file-browser-card__badge" aria-hidden="true">
            <UiIcon name="folder-open" size="1.25em" />
          </span>
          <span>
            <strong title={treeTitle}>{treeTitle}</strong>
            <small title={headerDetail}>{headerDetail}</small>
          </span>
        </span>
        <div className="file-browser-card__actions">
          {scoped && (
            <span className="file-browser-card__scope-pill" title={ru ? "Показаны только папки, выбранные хостом" : "Only folders shared by the host are accessible"}>
              {ru ? "Папки хоста" : "Host folders"}
            </span>
          )}
          {activeFile && onPlaceFile && (
            <button type="button" className="file-browser-card__place" onClick={() => onPlaceFile(activeFile)}>
              {ru ? "На холст" : "Open on canvas"}
            </button>
          )}
          {!scoped && (
            <button
              className="file-browser-card__choose"
              type="button"
              onClick={onChooseFolder}
              title={t(locale, "filesChooseFolder")}
              aria-label={t(locale, "filesChooseFolder")}
            >
              <UiIcon name="folder" size="1.15em" />
            </button>
          )}
          <button
            className="file-browser-card__close"
            type="button"
            onClick={onClose}
            title={t(locale, "close")}
            aria-label={t(locale, "close")}
          >
            <UiIcon name="close" size="1.15em" />
          </button>
        </div>
      </header>

      <div className="file-browser-card__body">
        <form
          className="file-browser-card__path"
          onSubmit={event => {
            event.preventDefault();
            navigateSafe(pathDraft);
          }}
        >
          <button
            type="button"
            className="file-browser-card__path-btn"
            aria-label={ru ? "На уровень выше" : "Parent folder"}
            title={ru ? "На уровень выше" : "Parent folder"}
            disabled={!canGoUp}
            onClick={() => navigateSafe(parentPath)}
          >
            ↑
          </button>
          <input
            aria-label={ru ? "Путь к папке" : "Folder path"}
            value={pathDraft}
            readOnly={scoped && sharedFolders.length === 0}
            onChange={event => {
              setPathDraft(event.target.value);
              if (pathError) setPathError(null);
            }}
            placeholder={ru ? "Путь к папке…" : "Folder path…"}
          />
          <button
            type="submit"
            className="file-browser-card__path-btn"
            aria-label={ru ? "Перейти" : "Go"}
            title={ru ? "Перейти" : "Go"}
            disabled={!pathDraft.trim() || (scoped && sharedFolders.length === 0)}
          >
            ↵
          </button>
        </form>

        <aside className="file-browser-card__sidebar">
          <div className="file-browser-card__sidebar-label">
            {scoped ? (ru ? "Папки хоста" : "Host folders") : (ru ? "Места" : "Places")}
          </div>
          <nav className="file-browser-card__places" aria-label={scoped ? (ru ? "Папки хоста" : "Host folders") : (ru ? "Папки и диски" : "Places and drives")}>
            {places.map(place => {
              const activePlace = Boolean(currentPath)
                && (normalizeSlashPath(currentPath) === normalizeSlashPath(place.path)
                  || (scoped && isInsideFolder(place.path, currentPath)));
              const label = scoped
                ? place.label
                : ru
                  ? ({ home: "Домой", desktop: "Рабочий стол", downloads: "Загрузки", disk: place.label })[place.kind]
                  : place.label;
              return (
                <button
                  type="button"
                  key={place.path}
                  title={place.path}
                  aria-current={activePlace ? "location" : undefined}
                  onClick={() => navigateSafe(place.path)}
                >
                  <UiIcon name="folder" size={14} />
                  <span>{label}</span>
                </button>
              );
            })}
            {scoped && places.length === 0 && (
              <p className="file-browser-card__places-empty">
                {ru ? "Хост не открыл ни одной папки" : "No host folders shared"}
              </p>
            )}
          </nav>
        </aside>

        <aside className="file-browser-card__tree">
          <div className="file-browser-card__tree-toolbar">
            <span className="file-browser-card__tree-search">
              <UiIcon name="search" size={14} />
              <input
                ref={quickOpenInput}
                value={quickOpenQuery}
                placeholder={t(locale, "filesQuickOpenPlaceholder")}
                aria-label={t(locale, "filesQuickOpen")}
                onChange={(event) => onQuickOpen(event.target.value)}
              />
            </span>
            {loading && <UiIcon name="working" size={14} />}
          </div>

          {trimmedQuery !== "" && (
            <div className="file-browser-card__quick-open" role="listbox" aria-label={t(locale, "filesQuickOpen")}>
              {quickOpenResults.length === 0 && !loading && (
                <p className="file-browser-card__quick-empty">{t(locale, "filesNoMatches")}</p>
              )}
              {quickOpenResults.map((relativePath) => (
                <button
                  key={relativePath}
                  className="file-browser-card__quick-result"
                  type="button"
                  role="option"
                  aria-selected={relativePath === activeFile}
                  title={relativePath}
                  onClick={() => {
                    onOpenFile(relativePath);
                    onQuickOpen("");
                  }}
                >
                  {relativePath}
                </button>
              ))}
            </div>
          )}

          {rootUnavailable ? (
            <TreeNotice icon="error" title={t(locale, "filesRootUnavailable")} detail={t(locale, "filesRootUnavailableHint")} />
          ) : root === null ? (
            <TreeNotice
              icon="folder"
              title={t(locale, "filesSelectRoot")}
              detail={scoped
                ? (ru ? "Выберите одну из папок хоста слева." : "Select one of the host folders on the left.")
                : t(locale, "filesSelectRootHint")}
            />
          ) : rows.length === 0 && !loading ? (
            <TreeNotice icon="folder" title={t(locale, "filesEmptyDirectory")} />
          ) : (
            <div className="file-browser-card__tree-list" role="tree">
              {rows.map((row) => (
                <button
                  key={row.entry.relativePath}
                  className={`file-browser-card__tree-row ${row.isDirectory ? "file-browser-card__tree-row--directory" : ""} ${row.entry.relativePath === activeFile ? "file-browser-card__tree-row--active" : ""}`}
                  type="button"
                  role="treeitem"
                  aria-expanded={row.isDirectory ? row.isExpanded : undefined}
                  aria-selected={row.entry.relativePath === activeFile}
                  style={{ "--tree-depth": row.depth } as React.CSSProperties}
                  title={row.entry.relativePath}
                  onClick={() => {
                    if (row.isDirectory) onOpenDirectory(row.entry.relativePath);
                    else onOpenFile(row.entry.relativePath);
                  }}
                  onDoubleClick={() => { if (!row.isDirectory) onPlaceFile?.(row.entry.relativePath); }}
                  onContextMenu={event => {
                    if (row.isDirectory || !onPlaceFile) return;
                    event.preventDefault();
                    event.stopPropagation();
                    const rect = event.currentTarget.closest("article")!.getBoundingClientRect();
                    setFileMenu({
                      path: row.entry.relativePath,
                      x: Math.max(0, Math.min(size.width - 220, (event.clientX - rect.left) / zoom)),
                      y: Math.max(0, Math.min(size.height - 80, (event.clientY - rect.top) / zoom))
                    });
                  }}
                >
                  <span className="file-browser-card__tree-caret" aria-hidden="true">
                    {row.isDirectory && <UiIcon name="chevron" size={13} />}
                  </span>
                  <UiIcon name={row.isDirectory ? "folder" : "file"} size={14} />
                  <span className="file-browser-card__tree-name">{row.entry.name}</span>
                </button>
              ))}
            </div>
          )}
        </aside>

        <section className="file-browser-card__viewer" aria-label={activeName ?? t(locale, "files")}>
          {activeName && (
            <div className="file-browser-card__preview-title" title={activeFile ?? undefined}>
              <UiIcon name="file" size={14} />
              <span>{activeName}</span>
            </div>
          )}
          {renderViewer()}
        </section>
      </div>

      {fileMenu && (
        <div
          className="file-browser-card__context"
          role="menu"
          style={{ left: fileMenu.x, top: fileMenu.y }}
          onKeyDown={event => { if (event.key === "Escape") setFileMenu(null); }}
        >
          <button type="button" role="menuitem" autoFocus onClick={() => { onPlaceFile?.(fileMenu.path); setFileMenu(null); }}>
            {ru ? "Открыть на холсте" : "Open on canvas"}
          </button>
          <button type="button" role="menuitem" onClick={() => setFileMenu(null)}>
            {ru ? "Отмена" : "Cancel"}
          </button>
        </div>
      )}

      <button
        className="file-browser-card__summary"
        type="button"
        aria-label={treeTitle}
        tabIndex={-1}
      >
        <span className="file-browser-card__summary-content">
          <UiIcon name="folder-open" size={34} />
          <strong>{treeTitle}</strong>
          <small>{headerDetail}</small>
        </span>
      </button>

      {RESIZE_DIRECTIONS.map((direction) => (
        <div
          key={direction}
          className={`terminal-card__resize-handle terminal-card__resize-handle--${direction}`}
          aria-hidden="true"
          onPointerDown={(event) => startResize(event, direction)}
          onPointerMove={resize}
          onPointerUp={endResize}
          onPointerCancel={endResize}
          onLostPointerCapture={cancelResize}
        />
      ))}
    </article>
  );

  function renderViewer(): React.JSX.Element {
    if (rootUnavailable) {
      return (
        <ViewerState
          icon="error"
          title={t(locale, "filesRootUnavailable")}
          detail={t(locale, "filesRootUnavailableHint")}
        />
      );
    }
    if (root === null) {
      return (
        <div className="file-browser-card__root-select" data-file-action="true">
          <UiIcon name="folder-open" size={34} />
          <strong>{t(locale, "filesSelectRoot")}</strong>
          <p>
            {scoped
              ? (ru ? "В режиме Duo доступны только папки, выбранные хостом." : "In Duo mode, only folders shared by the host are accessible.")
              : t(locale, "filesSelectRootHint")}
          </p>
          {scoped ? (
            places.length > 0 ? (
              <div className="file-browser-card__shared-picks">
                {places.map((place) => (
                  <button key={place.path} type="button" title={place.path} onClick={() => navigateSafe(place.path)}>
                    <UiIcon name="folder" size={15} />
                    <span>{place.label}</span>
                  </button>
                ))}
              </div>
            ) : null
          ) : (
            <button type="button" onClick={onChooseFolder}>
              <UiIcon name="folder" size={15} />{t(locale, "filesChooseFolder")}
            </button>
          )}
        </div>
      );
    }
    if (effectiveError !== null) {
      return <ViewerState icon="error" title={t(locale, "filesError")} detail={effectiveError} />;
    }
    if (activeFile === null) {
      return <ViewerState icon="folder" title={t(locale, "filesNoFile")} detail={t(locale, "filesNoFileHint")} />;
    }
    if (viewer === null) {
      return <ViewerState icon="working" title={t(locale, "filesLoading")} />;
    }
    switch (viewer.kind) {
      case "media":
        return (
          <div className="file-browser-card__media" data-file-action="true">
            {mediaError ? (
              <p role="alert">
                {ru
                  ? "Не удалось воспроизвести файл. Проверьте доступ к файлу. Поддерживаются H.264 MP4, WebM и MP3."
                  : "Cannot play this file. Check file access and codec support (H.264 MP4, WebM, MP3)."}
              </p>
            ) : viewer.mediaType.startsWith("video/") ? (
              <video key={viewer.url} src={viewer.url} controls playsInline preload="metadata" onError={() => setMediaError(true)} />
            ) : (
              <audio key={viewer.url} src={viewer.url} controls preload="metadata" onError={() => setMediaError(true)} />
            )}
            <small>{viewer.mediaType} · {viewer.sizeLabel}</small>
            {onPlaceFile && (
              <button type="button" onClick={() => onPlaceFile(activeFile)}>
                {ru ? "Открыть на холсте" : "Open on canvas"}
              </button>
            )}
          </div>
        );
      case "text":
        return (
          <>
            {viewer.truncated && (
              <div className="file-browser-card__viewer-banner" role="status">
                <UiIcon name="info" size={14} />
                <span>{t(locale, "filesTruncated")}</span>
                <small>{viewer.sizeLabel}</small>
              </div>
            )}
            {viewer.richDisabled ? (
              <>
                <div className="file-browser-card__viewer-banner" role="status">
                  <UiIcon name="info" size={14} />
                  <span>{t(locale, "filesRichDisabled")}</span>
                  <small>{viewer.sizeLabel}</small>
                </div>
                <pre className="file-browser-card__viewer-text" data-file-action="true">{viewer.content}</pre>
              </>
            ) : richView !== null ? (
              <div className="file-browser-card__rich" data-file-action="true">
                <Suspense fallback={<ViewerState icon="working" title={t(locale, "filesLoading")} />}>
                  {richView}
                </Suspense>
              </div>
            ) : (
              <pre className="file-browser-card__viewer-text" data-file-action="true">{viewer.content}</pre>
            )}
          </>
        );
      case "image":
        return (
          <div className="file-browser-card__viewer-image-wrap" data-file-action="true">
            <img
              className="file-browser-card__viewer-image"
              src={viewer.dataUrl}
              alt={activeName ?? ""}
              draggable={false}
            />
            <small>{viewer.mediaType} · {viewer.sizeLabel}</small>
          </div>
        );
      case "unsupported":
        return (
          <ViewerState
            icon="error"
            title={t(locale, "filesUnsupported")}
            detail={unsupportedText}
          />
        );
      case "too-large":
        return (
          <ViewerState
            icon="error"
            title={t(locale, "filesTooLarge")}
            detail={`${viewer.sizeLabel}`}
          />
        );
    }
  }
}

function ViewerState({ icon, title, detail }: {
  icon: React.ComponentProps<typeof UiIcon>["name"];
  title: string;
  detail?: string;
}): React.JSX.Element {
  return (
    <div className="file-browser-card__viewer-state">
      <UiIcon name={icon} size={36} />
      <strong>{title}</strong>
      {detail && <small>{detail}</small>}
    </div>
  );
}

function TreeNotice({ icon, title, detail }: {
  icon: React.ComponentProps<typeof UiIcon>["name"];
  title: string;
  detail?: string;
}): React.JSX.Element {
  return (
    <div className="file-browser-card__tree-notice">
      <UiIcon name={icon} size={22} />
      <strong>{title}</strong>
      {detail && <small>{detail}</small>}
    </div>
  );
}

function unsupportedReasonText(locale: LocaleId, reason: "binary" | "not-permitted" | "unavailable"): string {
  if (reason === "binary") return t(locale, "filesUnsupportedBinary");
  if (reason === "not-permitted") return t(locale, "filesUnsupportedNotPermitted");
  return t(locale, "filesUnsupportedUnavailable");
}

function basename(relativePath: string): string {
  const index = relativePath.lastIndexOf("/");
  return index === -1 ? relativePath : relativePath.slice(index + 1);
}

function constrainFileBrowserResize(bounds: SessionBounds, direction: ResizeDirection): SessionBounds {
  const right = bounds.position.x + bounds.size.width;
  const bottom = bounds.position.y + bounds.size.height;
  const width = clamp(bounds.size.width, FILE_CARD_MIN_SIZE.width, FILE_CARD_MAX_SIZE.width);
  const height = clamp(bounds.size.height, FILE_CARD_MIN_SIZE.height, FILE_CARD_MAX_SIZE.height);
  return {
    position: {
      x: direction.includes("w") ? right - width : bounds.position.x,
      y: direction.includes("n") ? bottom - height : bounds.position.y
    },
    size: { width, height }
  };
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}
