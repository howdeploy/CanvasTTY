//! Rust host for the exact libghostty-vt 1.0.2 ABI shipped by CanvasTTY 2.2.2.
//! Fixed, validated module. No WASI, host imports or application scripting.
use alacritty_terminal::{
    event::WindowSize,
    index::{Column, Line, Point},
    term::{
        RenderableCursor,
        cell::{Cell, Flags},
    },
    vte::ansi::{Color, CursorShape, Rgb},
};
use std::sync::{Arc, LazyLock};
use wasmi::{
    Engine, Error, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc,
};

type Result<T> = std::result::Result<T, Error>;
const DATA: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/ghostty/ghostty-vt.wasm"
));
const IO: usize = 32768;
const SCRATCH: usize = 1024;
static MODULE: LazyLock<std::result::Result<Module, String>> = LazyLock::new(|| {
    let engine = Engine::default();
    Module::new(&engine, DATA).map_err(|e| e.to_string())
});

type Getter = TypedFunc<(u32, u32, u32), i32>;
type NewHandle = TypedFunc<(u32, u32), i32>;

#[derive(Clone)]
pub(crate) struct Frame {
    pub rows: Vec<Arc<[Cell]>>,
    pub cursor: RenderableCursor,
    pub blink: bool,
}
pub(super) struct Vt {
    store: Store<StoreLimits>,
    memory: Memory,
    scratch: u32,
    terminal: u32,
    state: u32,
    iter: u32,
    cells: u32,
    write: TypedFunc<(u32, u32, u32), ()>,
    resize: TypedFunc<(u32, u32, u32, u32, u32), i32>,
    scroll: TypedFunc<(u32, u32), i32>,
    get: Getter,
    update: NewHandle,
    state_get: Getter,
    clean: TypedFunc<u32, i32>,
    row_next: TypedFunc<u32, i32>,
    row_get: Getter,
    row_info: TypedFunc<(u64, u32, u32), i32>,
    cell_next: TypedFunc<u32, i32>,
    cell_get: Getter,
    width: usize,
    height: usize,
    cell: (u16, u16),
    cache: Option<Arc<Frame>>,
    offset: usize,
    changed: bool,
}

fn check(code: i32, operation: &str) -> Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(Error::new(format!("Ghostty {operation} ({code})")))
    }
}
impl Vt {
    pub fn new(size: WindowSize, history: usize) -> Result<Self> {
        let module = MODULE.as_ref().map_err(|e| Error::new(e.clone()))?;
        let engine = module.engine();
        let mut store = Store::new(
            engine,
            StoreLimitsBuilder::new()
                .memory_size(96 * 1024 * 1024)
                .build(),
        );
        store.limiter(|a| a);
        let instance = Linker::new(engine).instantiate_and_start(&mut store, module)?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| Error::new("Missing Ghostty memory"))?;
        macro_rules! bind {
            ($name:literal) => {
                instance.get_typed_func(&store, concat!("ghostty_", $name))?
            };
        }
        let alloc: TypedFunc<u32, u32> = bind!("wasm_alloc");
        let scratch = alloc.call(&mut store, (SCRATCH + IO) as u32)?;
        if scratch == 0 {
            return Err(Error::new("Ghostty allocation failed"));
        }
        let new: TypedFunc<(u32, u32, u32, u32), i32> = bind!("terminal_new");
        let opaque: TypedFunc<(), u32> = bind!("wasm_alloc_opaque");
        let take: TypedFunc<u32, u32> = bind!("wasm_take_opaque");
        let slot = opaque.call(&mut store, ())?;
        if slot == 0 {
            return Err(Error::new("Missing Ghostty handle"));
        }
        let width = u32::from(size.num_cols).clamp(2, 400);
        let height = u32::from(size.num_lines).clamp(1, 200);
        check(new.call(&mut store, (0, slot, width, height))?, "create")?;
        let terminal = take.call(&mut store, slot)?;
        let state_new: NewHandle = bind!("render_state_new");
        let iter_new: NewHandle = bind!("render_state_row_iterator_new");
        let cells_new: NewHandle = bind!("render_state_row_cells_new");
        let mut handle = |f: NewHandle| -> Result<u32> {
            check(f.call(&mut store, (0, slot))?, "render handle")?;
            take.call(&mut store, slot)
        };
        let state = handle(state_new)?;
        let iter = handle(iter_new)?;
        let cells = handle(cells_new)?;
        if [terminal, state, iter, cells].contains(&0) {
            return Err(Error::new("Null Ghostty handle"));
        }
        let set: Getter = bind!("terminal_set");
        for (option, value) in [(29, history.min(100_000) as u32), (23, 1), (24, 1)] {
            memory.write(&mut store, scratch as usize, &value.to_le_bytes())?;
            check(set.call(&mut store, (terminal, option, scratch))?, "option")?;
        }
        let mut vt = Self {
            memory,
            scratch,
            terminal,
            state,
            iter,
            cells,
            write: bind!("terminal_vt_write"),
            resize: bind!("terminal_resize"),
            scroll: bind!("terminal_scroll_viewport"),
            get: bind!("terminal_get"),
            update: bind!("render_state_update"),
            state_get: bind!("render_state_get"),
            clean: bind!("render_state_clean"),
            row_next: bind!("render_state_row_iterator_next"),
            row_get: bind!("render_state_row_get"),
            row_info: bind!("row_get"),
            cell_next: bind!("render_state_row_cells_next"),
            cell_get: bind!("render_state_row_cells_get"),
            store,
            width: width as usize,
            height: height as usize,
            cell: (0, 0),
            cache: None,
            offset: 0,
            changed: true,
        };
        vt.resize(size)?;
        Ok(vt)
    }
    pub fn write(&mut self, data: &[u8]) -> Result<()> {
        let start = self.scratch + SCRATCH as u32;
        for chunk in data.chunks(IO) {
            self.memory.write(&mut self.store, start as usize, chunk)?;
            self.write
                .call(&mut self.store, (self.terminal, start, chunk.len() as u32))?;
            self.changed = true;
        }
        Ok(())
    }
    pub fn resize(&mut self, size: WindowSize) -> Result<()> {
        let cols = u32::from(size.num_cols).clamp(2, 400);
        let rows = u32::from(size.num_lines).clamp(1, 200);
        let cell = (size.cell_width.max(1), size.cell_height.max(1));
        if (cols as usize, rows as usize, cell) == (self.width, self.height, self.cell) {
            return Ok(());
        }
        check(
            self.resize.call(
                &mut self.store,
                (
                    self.terminal,
                    cols,
                    rows,
                    u32::from(cell.0),
                    u32::from(cell.1),
                ),
            )?,
            "resize",
        )?;
        self.width = cols as usize;
        self.height = rows as usize;
        self.cell = cell;
        self.cache = None;
        self.changed = true;
        Ok(())
    }
    fn read<const N: usize>(&self) -> Result<[u8; N]> {
        let mut v = [0; N];
        self.memory
            .read(&self.store, self.scratch as usize, &mut v)?;
        Ok(v)
    }
    fn put(&mut self, value: u32) -> Result<()> {
        self.memory
            .write(&mut self.store, self.scratch as usize, &value.to_le_bytes())?;
        Ok(())
    }
    fn field<const N: usize>(&mut self, f: Getter, id: u32, key: u32) -> Result<[u8; N]> {
        check(f.call(&mut self.store, (id, key, self.scratch))?, "read")?;
        self.read()
    }
    pub fn synchronized(&mut self) -> Result<bool> {
        self.put(2026)?;
        Ok(self.field::<3>(self.get, self.terminal, 37)?[2] != 0)
    }
    pub(super) fn has_offset(&mut self, offset: usize) -> Result<bool> {
        if offset == 0 {
            return Ok(true);
        }
        let data = self.field::<24>(self.get, self.terminal, 9)?;
        let total = u64::from_le_bytes(data[..8].try_into().unwrap());
        let height = u64::from_le_bytes(data[16..24].try_into().unwrap());
        Ok(offset as u64 <= total.saturating_sub(height))
    }
    fn seek(&mut self, offset: usize) -> Result<()> {
        let data = self.field::<24>(self.get, self.terminal, 9)?;
        let field = |i| u64::from_le_bytes(data[i..i + 8].try_into().unwrap());
        let top = field(0)
            .saturating_sub(field(16))
            .checked_sub(offset as u64)
            .ok_or_else(|| Error::new("Ghostty viewport before history"))?;
        if top != field(8) {
            self.put(if offset == 0 { 1 } else { 3 })?;
            self.memory.write(
                &mut self.store,
                self.scratch as usize + 8,
                &top.to_le_bytes(),
            )?;
            check(
                self.scroll
                    .call(&mut self.store, (self.terminal, self.scratch))?,
                "scroll",
            )?;
        }
        Ok(())
    }
    pub fn frame(&mut self, offset: usize) -> Result<Arc<Frame>> {
        if !self.changed
            && self.offset == offset
            && let Some(f) = &self.cache
        {
            return Ok(f.clone());
        }
        if offset != 0 || self.offset != 0 {
            self.seek(offset)?;
        }
        check(
            self.update
                .call(&mut self.store, (self.state, self.terminal))?,
            "update",
        )?;
        let dirty = u32::from_le_bytes(self.field::<4>(self.state_get, self.state, 3)?);
        let all = self.cache.is_none() || self.offset != offset || dirty == 2;
        self.put(20)?;
        let rec = self.field::<20>(self.state_get, self.state, 18)?;
        let col = u16::from_le_bytes([rec[6], rec[7]]) as usize;
        let y = u16::from_le_bytes([rec[8], rec[9]]) as i32;
        let shape = if rec[4] == 0 || rec[11] == 0 {
            CursorShape::Hidden
        } else {
            match rec[16] {
                0 => CursorShape::Beam,
                2 => CursorShape::Underline,
                3 => CursorShape::HollowBlock,
                _ => CursorShape::Block,
            }
        };
        let cursor = RenderableCursor {
            shape,
            point: Point::new(
                Line(y - offset as i32),
                Column(col.saturating_sub(usize::from(rec[10] != 0))),
            ),
        };
        let mut rows = Vec::with_capacity(self.height);
        self.put(self.iter)?;
        check(
            self.state_get
                .call(&mut self.store, (self.state, 4, self.scratch))?,
            "rows",
        )?;
        while rows.len() < self.height && self.row_next.call(&mut self.store, self.iter)? != 0 {
            if !all
                && self.field::<1>(self.row_get, self.iter, 1)?[0] == 0
                && let Some(prev) = self.cache.as_ref().and_then(|c| c.rows.get(rows.len()))
            {
                rows.push(prev.clone());
                continue;
            }
            let raw = u64::from_le_bytes(self.field::<8>(self.row_get, self.iter, 2)?);
            self.put(self.cells)?;
            check(
                self.row_get
                    .call(&mut self.store, (self.iter, 3, self.scratch))?,
                "cells",
            )?;
            let mut cells = Vec::with_capacity(self.width);
            while cells.len() < self.width && self.cell_next.call(&mut self.store, self.cells)? != 0
            {
                cells.push(self.cell()?);
            }
            if cells.len() != self.width {
                return Err(Error::new("Ghostty row width"));
            }
            check(
                self.row_info
                    .call(&mut self.store, (raw, 1, self.scratch))?,
                "wrap",
            )?;
            if self.read::<1>()?[0] != 0 {
                cells.last_mut().unwrap().flags.insert(Flags::WRAPLINE);
            }
            rows.push(Arc::from(cells));
        }
        if rows.len() != self.height {
            return Err(Error::new("Ghostty grid height"));
        }
        check(self.clean.call(&mut self.store, self.state)?, "clean")?;
        let frame = Arc::new(Frame {
            rows,
            cursor,
            blink: rec[12] != 0,
        });
        self.cache = Some(frame.clone());
        self.offset = offset;
        self.changed = false;
        Ok(frame)
    }
    fn cell(&mut self) -> Result<Cell> {
        let raw = u64::from_le_bytes(self.field::<8>(self.cell_get, self.cells, 1)?);
        let mut cell = Cell::default();
        if raw == 0 {
            return Ok(cell);
        }
        let bits = ((raw >> 2) & 0xffffff) as u32;
        cell.flags = match (raw >> 42) & 3 {
            1 => Flags::WIDE_CHAR,
            2 => Flags::WIDE_CHAR_SPACER,
            3 => Flags::LEADING_WIDE_CHAR_SPACER,
            _ => Flags::empty(),
        };
        match raw & 3 {
            0 | 1 => {
                if bits >= 32 {
                    cell.c = char::from_u32(bits & 0x1fffff).unwrap_or(char::REPLACEMENT_CHARACTER);
                }
                if raw & 3 == 1 {
                    let pos = self.scratch + SCRATCH as u32;
                    self.put(pos)?;
                    self.memory.write(
                        &mut self.store,
                        self.scratch as usize + 4,
                        &512u32.to_le_bytes(),
                    )?;
                    let result = self
                        .cell_get
                        .call(&mut self.store, (self.cells, 9, self.scratch))?;
                    if result == 0 {
                        let rec = self.read::<12>()?;
                        let n = u32::from_le_bytes(rec[8..12].try_into().unwrap()) as usize;
                        if n <= 512 {
                            let start = pos as usize;
                            if let Ok(text) = std::str::from_utf8(
                                &self.memory.data(&self.store)[start..start + n],
                            ) {
                                let mut chars = text.chars();
                                if let Some(c) = chars.next() {
                                    cell.c = c;
                                }
                                for c in chars {
                                    cell.push_zerowidth(c);
                                }
                            }
                        }
                    }
                }
            }
            2 => cell.bg = Color::Indexed(bits as u8),
            _ => {
                cell.bg = Color::Spec(Rgb {
                    r: bits as u8,
                    g: (bits >> 8) as u8,
                    b: (bits >> 16) as u8,
                })
            }
        }
        if self.field::<1>(self.cell_get, self.cells, 8)?[0] != 0 {
            let style = self.field::<14>(self.cell_get, self.cells, 2)?;
            let bits = u16::from_le_bytes([style[12], style[13]]);
            let color = |at: usize| {
                let [kind, r, g, b] = style[at..at + 4] else {
                    unreachable!()
                };
                match kind {
                    1 => Some(Color::Indexed(if at == 0 && bits & 1 != 0 && r < 8 {
                        r + 8
                    } else {
                        r
                    })),
                    2 => Some(Color::Spec(Rgb { r, g, b })),
                    _ => None,
                }
            };
            if let Some(c) = color(0) {
                cell.fg = c;
            }
            if let Some(c) = color(4) {
                cell.bg = c;
            }
            cell.set_underline_color(color(8));
            for (mask, flag) in [
                (1, Flags::BOLD),
                (2, Flags::ITALIC),
                (4, Flags::DIM),
                (16, Flags::INVERSE),
                (32, Flags::HIDDEN),
                (64, Flags::STRIKEOUT),
            ] {
                if bits & mask != 0 {
                    cell.flags.insert(flag);
                }
            }
            cell.flags.insert(match (bits >> 8) & 7 {
                1 => Flags::UNDERLINE,
                2 => Flags::DOUBLE_UNDERLINE,
                3 => Flags::UNDERCURL,
                4 => Flags::DOTTED_UNDERLINE,
                5 => Flags::DASHED_UNDERLINE,
                _ => Flags::empty(),
            });
        }
        Ok(cell)
    }
    pub(super) fn previous(&self, offset: usize) -> Option<Arc<Frame>> {
        self.cache
            .as_ref()
            .filter(|_| self.offset == offset)
            .cloned()
    }
    pub(super) fn pending(&self) -> bool {
        self.changed
    }
}

#[test]
fn same_grid_still_updates_pixel_metrics() {
    let mut size = WindowSize {
        num_cols: 80,
        num_lines: 24,
        cell_width: 8,
        cell_height: 16,
    };
    let mut vt = Vt::new(size, 512).unwrap();
    assert_eq!(vt.cell, (8, 16));
    vt.write(b"unchanged").unwrap();
    let before = vt.frame(0).unwrap();
    size.cell_width = 11;
    size.cell_height = 22;
    vt.resize(size).unwrap();
    assert_eq!(vt.cell, (11, 22));
    let after = vt.frame(0).unwrap();
    assert!(!Arc::ptr_eq(&before, &after));
    assert_eq!(after.rows[0][0].c, 'u');
}
