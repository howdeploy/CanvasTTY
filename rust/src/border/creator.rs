use super::{
    Picker,
    pack::{self, Insets, SLOTS, Source},
};
use crate::{
    controls::{self, Palette},
    fonts, skin, workshop,
};
use eframe::egui::*;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, mpsc},
};

const GUIDE: &str =
    "https://github.com/teo-nex/CanvasTTY-design-for-agents/blob/main/AGENT_START.md";
const BRIEF: [&str; 2] = [
    include_str!("../../assets/pixel-brief-ru.txt"),
    include_str!("../../assets/pixel-brief-en.txt"),
];
const LEVELS: [[&str; 2]; 3] = [
    ["Простая рамка", "Minimal frame"],
    ["Детальная рамка", "Detailed frame"],
    ["Мастер · Оркестратор", "Master · Orchestrator"],
];
const STATES: [[&str; 2]; 3] = [
    ["Ожидание", "Idle"],
    ["Работа", "Working"],
    ["Готово", "Done"],
];
const IMAGE: &[&str] = &["png", "apng", "gif", "webp"];
const MEDIA: &[&str] = &["png", "apng", "gif", "webp", "mp4", "webm"];
type Thumb = Arc<OnceLock<Option<TextureHandle>>>;
type Job = mpsc::Receiver<Result<Arc<pack::Pack>, String>>;

pub(crate) struct Creator {
    name: String,
    archive: Option<PathBuf>,
    files: [Option<PathBuf>; 10],
    thumbs: [Option<Thumb>; 10],
    settings: [Insets; 3],
    level: usize,
    copied: bool,
    first: bool,
    message: String,
    job: Option<Job>,
}
impl Default for Creator {
    fn default() -> Self {
        Self {
            name: String::new(),
            archive: None,
            files: Default::default(),
            thumbs: Default::default(),
            settings: [
                [10., 10., 16., 16.],
                [14., 14., 18., 19.],
                [15., 15., 21., 22.],
            ]
            .map(|[left, right, top, bottom]| Insets {
                left,
                right,
                top,
                bottom,
            }),
            level: 0,
            copied: false,
            first: true,
            message: String::new(),
            job: None,
        }
    }
}

fn guess(file: &Path) -> Option<usize> {
    let ext = file.extension()?.to_str()?.to_ascii_lowercase();
    if !MEDIA.contains(&ext.as_str()) {
        return None;
    }
    let stem = file.file_stem()?.to_string_lossy().to_ascii_lowercase();
    let mut pieces = stem
        .rsplit(|c: char| c.is_whitespace() || matches!(c, '-' | '_'))
        .filter(|v| !v.is_empty());
    let last = pieces.next()?;
    if last == "background" {
        return Some(9);
    }
    if !IMAGE.contains(&ext.as_str()) {
        return None;
    }
    let level = match pieces.next()? {
        "l1" | "minimal" => 0,
        "l2" | "detailed" => 1,
        "master" => 2,
        _ => return None,
    };
    let state = match last {
        "idle" => 0,
        "working" => 1,
        "completed" | "complete" | "done" => 2,
        _ => return None,
    };
    Some(level * 3 + state)
}
fn tool(ui: &mut Ui, text: &str, icon: &str, filled: bool) -> bool {
    let font = FontId::proportional(14.);
    let color = Color32::from_gray(244);
    let label = ui.painter().layout_no_wrap(text.into(), font, color);
    let width = (label.size().x + 45.).min(ui.max_rect().width());
    let (r, resp) =
        ui.allocate_exact_size(vec2(width, if filled { 32. } else { 36. }), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), text));
    let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    if resp.hovered() || resp.has_focus() {
        p.rect_filled(r, 4., Color32::from_white_alpha(57));
        p.rect_stroke(
            r,
            4.,
            (1., ui.visuals().selection.bg_fill),
            StrokeKind::Inside,
        );
    } else if filled {
        p.rect_filled(r, 4., Color32::from_white_alpha(88));
    }
    skin::glyph(&p, r.left_center() + vec2(18., 0.), icon, 16., color);
    p.galley(
        r.left_center() + vec2(34., -label.size().y * 0.5),
        label,
        color,
    );
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}
fn filename(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

impl Creator {
    fn assign(&mut self, paths: Vec<PathBuf>, target: Option<usize>, l: usize) {
        self.message.clear();
        if let [path] = paths.as_slice()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            if !path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= 150 * 1024 * 1024)
            {
                self.message = [
                    "Нужен ZIP размером до 150 МБ.",
                    "Choose a ZIP up to 150 MB.",
                ][l]
                    .into();
                return;
            }
            if self.name.trim().is_empty() {
                self.name = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .chars()
                    .take(64)
                    .collect()
            }
            self.archive = Some(path.clone());
            self.files = Default::default();
            self.thumbs = Default::default();
            return;
        }
        let selected = if paths.len() == 1 { target } else { None };
        let mut added = false;
        for path in paths {
            let Some(i) = selected.or_else(|| guess(&path)) else {
                continue;
            };
            let formats = if i == 9 { MEDIA } else { IMAGE };
            if !path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| formats.iter().any(|k| k.eq_ignore_ascii_case(s)))
            {
                continue;
            }
            self.archive = None;
            self.files[i] = Some(path);
            self.thumbs[i] = None;
            added = true;
        }
        if !added {
            self.message = [
                "Не удалось определить роли по именам файлов.",
                "No media roles were found in filenames.",
            ][l]
                .into();
        }
    }
    fn start(&mut self, ctx: &Context) {
        if self.job.is_some() || self.name.trim().is_empty() {
            return;
        }
        let source = if let Some(path) = &self.archive {
            Source::Archive(path.clone())
        } else if self.files.iter().all(Option::is_some) {
            Source::Files(Box::new(self.files.clone().map(Option::unwrap)))
        } else {
            return;
        };
        let (tx, rx) = mpsc::sync_channel(1);
        self.job = Some(rx);
        let ctx = ctx.clone();
        let name = self.name.clone();
        let settings = self.settings;
        std::thread::spawn(move || {
            let result = pack::install(&name, source, Some(settings));
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    fn position(
        &mut self,
        ui: &mut Ui,
        i: usize,
        l: usize,
        size: Vec2,
        target: &mut Option<usize>,
    ) {
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let caption = if i == 9 {
            ["Фон Canvas", "Canvas background"][l].into()
        } else {
            format!("{} · {}", LEVELS[i / 3][l], STATES[i % 3][l])
        };
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &caption));
        if response.on_hover_cursor(CursorIcon::PointingHand).clicked()
            && let Some(path) = workshop::pick_file(&caption, if i == 9 { MEDIA } else { IMAGE })
        {
            self.assign(vec![path], Some(i), l);
        }
        if !ui.is_rect_visible(rect) {
            return;
        }
        if ui.rect_contains_pointer(rect) {
            *target = Some(i);
        }
        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        p.rect_filled(rect, 5., Color32::from_rgb(12, 14, 20));
        let mut file = SLOTS[i].to_owned() + ".png / .gif / .webp";
        if let Some(path) = &self.files[i] {
            file = filename(path);
            if self.thumbs[i].is_none() && self.thumbs.iter().flatten().all(|t| t.get().is_some()) {
                let holder = Thumb::default();
                self.thumbs[i] = Some(holder.clone());
                let path = path.clone();
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let tex = pack::poster(&path)
                        .map(|img| ctx.load_texture("Theme asset", img, TextureOptions::LINEAR));
                    let _ = holder.set(tex);
                    ctx.request_repaint();
                });
            }
            if let Some(Some(tex)) = self.thumbs[i].as_ref().and_then(|t| t.get()) {
                p.image(
                    tex.id(),
                    rect,
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
            }
        } else {
            skin::glyph(
                &p,
                rect.center() + vec2(0., 6.),
                "image",
                20.,
                Color32::LIGHT_GRAY,
            );
            if rect.height() >= 105. {
                p.text(
                    rect.center() + vec2(0., 29.),
                    Align2::CENTER_CENTER,
                    ["Нажмите или перетащите файл", "Click or drop a file"][l],
                    FontId::proportional(11.),
                    Color32::LIGHT_GRAY,
                );
            }
        }
        p.rect_filled(
            rect.with_max_y(rect.top() + 39.),
            4.,
            Color32::from_black_alpha(114),
        );
        for (str, y, font, col) in [
            (caption, 5., fonts::strong(11.5), Color32::WHITE),
            (file, 22., FontId::monospace(10.), Color32::LIGHT_GRAY),
        ] {
            let galley = crate::card_summary::line(&p, &str, font, col, rect.width() - 14., 0.);
            p.galley(rect.min + vec2(7., y), galley, col);
        }
    }

    fn sliders(&mut self, ui: &mut Ui, c: Palette, l: usize) {
        ui.label(["Отступы оставляют место для рамки вокруг текста терминала. Меняйте их, если рисунок перекрывает текст.","Adjust the margins if artwork overlaps the terminal text."][l]);
        if let Some(n) = controls::segments(ui, c, &LEVELS.map(|v| v[l]), Some(self.level), 3) {
            self.level = n;
        }
        let a = &mut self.settings[self.level];
        let old = *a;
        let rows = [
            (["Слева", "Left"], &mut a.left, old.right),
            (["Справа", "Right"], &mut a.right, old.left),
            (["Сверху", "Top"], &mut a.top, old.bottom),
            (["Снизу", "Bottom"], &mut a.bottom, old.top),
        ];
        let columns = if ui.available_width() < 460. { 1 } else { 2 };
        let mut rows = rows.into_iter();
        for _ in 0..4 / columns {
            ui.columns(columns, |cols| {
                for col in cols {
                    let Some((label, value, other)) = rows.next() else {
                        return;
                    };
                    col.horizontal(|ui| {
                        ui.add_sized([60., 30.], Label::new(label[l]));
                        let mut v = *value as f64;
                        let badge = format!("{v:.0}%");
                        if controls::slider(
                            ui,
                            &mut v,
                            2.0..=f64::from(35f32.min(55. - other)),
                            1.,
                            &badge,
                            c,
                        )
                        .changed()
                        {
                            *value = v as f32;
                        }
                    });
                }
            });
        }
    }
}

impl Picker {
    pub(crate) fn dialog(&mut self, ctx: &Context, prefs: &mut Value, l: usize) -> bool {
        let Some(mut draft) = self.creator.take() else {
            return false;
        };
        if let Some(job) = &draft.job {
            match job.try_recv() {
                Ok(Ok(pack)) => {
                    prefs["terminalBorderSkin"] = pack.id.clone().into();
                    return true;
                }
                Ok(Err(message)) => {
                    draft.message = message;
                    draft.job = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    draft.message = ["Импорт прерван", "Import interrupted"][l].into();
                    draft.job = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let c = controls::palette(prefs);
        let mut close = false;
        let mut target = None;
        let mut choose = false;
        let mut multiple = false;
        let mut submit = false;
        let busy = draft.job.is_some();
        let size =
            (ctx.screen_rect().size() - vec2(32., 32.)).clamp(vec2(260., 210.), vec2(1020., 960.));
        let surface = Color32::from_rgb(28, 32, 42);
        let panel=Modal::new("theme-creator".into())
            .backdrop_color(Color32::from_rgba_unmultiplied(8,10,15,201))
            .frame(Frame::new().fill(surface).corner_radius(8.).stroke((1.,c.muted.gamma_multiply(0.35))))
            .show(ctx,|ui|{
                ui.set_width(size.x);
                ui.spacing_mut().item_spacing.y=0.;
                let bar=||Frame::new().fill(surface).inner_margin(Margin::symmetric(18,12));
                bar().show(ui,|ui|{
                    ui.set_min_size(vec2(size.x-36.,34.));
                    ui.horizontal(|ui|{
                        ui.label(RichText::new(["Новая тема / живой скин","New theme / live skin"][l]).font(fonts::strong(if size.x<400.{13.}else{17.})));
                        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                            close=ui.add_enabled(!busy,Button::new("×").min_size(Vec2::splat(30.))).clicked();
                        });
                    });
                });
                let height=size.y-119.;
                ScrollArea::vertical().id_salt("theme-body").max_height(height).auto_shrink([false,false]).show(ui,|ui|{
                    ui.add_enabled_ui(!busy,|ui|{
                        Frame::new().inner_margin(18.).show(ui,|ui|{
                            let w=ui.available_width();
                            ui.set_width(w);
                            ui.spacing_mut().item_spacing=vec2(10.,10.);
                            let wide=w>=680.;
                            Frame::new().inner_margin(14.).fill(surface).corner_radius(6.).show(ui,|ui|{
                                ui.horizontal_top(|ui|{
                                    let text_width=ui.available_width()-if wide{238.}else{0.};
                                    ui.allocate_ui_with_layout(vec2(text_width,0.),Layout::top_down(Align::Min),|ui|{
                                        ui.set_width(text_width);
                                        if wide {ui.add_space(33.);}
                                        ui.strong(["Соберите тему с помощью агента","Build a theme with your agent"][l]);
                                        for label in [
                                            ["1. Скопируйте задание ниже, вставьте его в чат агента, опишите стиль и приложите референс.","1. Copy the brief below, paste it into your agent chat, describe the style and attach a reference."],
                                            ["2. Загрузите ZIP или 10 файлов. Нужны 9 рамок PNG, APNG, GIF или WebP и фон. Для фона также подходят MP4 и WebM.","2. Add a ZIP or 10 files. Use nine PNG, APNG, GIF or WebP frames and a background. MP4 and WebM also work as backgrounds."],
                                            ["3. Назовите тему и нажмите «Создать тему». Её рамки и фон можно выбирать независимо в оформлении.","3. Name the theme and select “Create theme”. Choose its borders and background independently in Appearance."]
                                        ]{ui.label(RichText::new(label[l]).size(12.));}
                                    });
                                    if wide{
                                        ui.vertical(|ui|{
                                            ui.set_width(220.);
                                            let (area,_)=ui.allocate_exact_size(vec2(220.,146.),Sense::hover());
                                            ui.painter().rect_filled(area,4.,Color32::from_rgb(20,20,25));
                                            if let Some(tex)=self.thumb(ui.painter(),"sakura",Some("frame:sakura")){
                                                ui.painter().image(tex.id(),area,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),Color32::WHITE);
                                            }
                                            ui.small(["Пример детальной рамки «Сакура»","Detailed Sakura border"][l]);
                                        });
                                    }
                                });
                            });
                            ui.add_space(6.);
                            ui.label(["Название темы","Theme name"][l]);
                            ui.horizontal_wrapped(|ui|{
                                let zip=["Загрузить ZIP","Add ZIP"][l];
                                let files=["Загрузить файлы","Add files"][l];
                                let tools=[zip,files].into_iter().map(|label| ui.painter().layout_no_wrap(label.into(),FontId::proportional(14.),c.fg).size().x.ceil()+45.).sum::<f32>()+ui.spacing().item_spacing.x*2.+3.;
                                let width=if w-tools>=140.{w-tools}else{w};
                                let edit=ui.add_sized([width,35.],controls::entry(&mut draft.name,["Моя тема","My theme"][l]).char_limit(64));
                                if std::mem::take(&mut draft.first){edit.request_focus();}
                                choose=tool(ui,zip,"folder",false);
                                multiple=tool(ui,files,"folder",false);
                            });
                            ui.horizontal_wrapped(|ui|{
                                let label=if draft.copied{["Задание скопировано","Brief copied"][l]}else{["Скопировать задание агенту","Copy agent brief"][l]};
                                if tool(ui,label,"copy",true){ctx.copy_text(BRIEF[l].trim_end().into());draft.copied=true;}
                                if tool(ui,["Подробнее о формате","Format guide"][l],"info",true){ctx.open_url(OpenUrl::new_tab(GUIDE));}
                            });
                            if let Some(path)=draft.archive.as_ref(){
                                ui.label(["ZIP будет проверен при создании темы. Предпросмотр рамок появится после установки.","The ZIP will be validated when you create the theme. You can preview the frames after installation."][l]);
                                let name=filename(path);
                                ui.horizontal_wrapped(|ui|{
                                    ui.label(&name);
                                    if ui.button(["Убрать ZIP","Remove ZIP"][l]).clicked(){draft.archive=None;}
                                });
                            }else{
                                ui.add_space(6.);
                                ui.label(RichText::new(["Нажмите на ячейку или перетащите файл для предпросмотра. APNG, GIF и WebP поддерживают анимацию. Для фона доступны MP4 и WebM. В строках — простая, детальная рамка и Мастер для оркестратора, в столбцах — ожидание, работа и готово.","Click a slot or drop a file for a preview. APNG, GIF and WebP support animation. MP4 and WebM are available for the background. Rows show minimal, detailed and master frames. Columns show idle, working and completed states."][l]).size(12.));
                                ui.add_space(3.);
                                let columns=if w<360.{1}else if w<570.{2}else{3};
                                let width=(w-10.*(columns-1)as f32)/columns as f32;
                                let slot=vec2(width,width*2./3.);
                                for row in (0..9).step_by(columns){
                                    ui.horizontal(|ui|for i in row..(row+columns).min(9){
                                        draft.position(ui,i,l,slot,&mut target);
                                    });
                                }
                            }
                            ui.add_space(5.);
                            if draft.archive.is_some(){draft.sliders(ui,c,l);}
                            else if wide{
                                ui.horizontal(|ui|{
                                    draft.position(ui,9,l,vec2(300.,200.),&mut target);
                                    ui.vertical(|ui|draft.sliders(ui,c,l));
                                });
                            }else{
                                let width=w.min(300.);
                                draft.position(ui,9,l,vec2(width,width*2./3.),&mut target);
                                draft.sliders(ui,c,l);
                            }
                        });
                    });
                });
                bar().show(ui,|ui|{
                    let n=draft.files.iter().flatten().count();
                    ui.set_min_size(vec2(size.x-36.,37.));
                    ui.horizontal(|ui|{
                        let notice=if draft.message.is_empty(){draft.archive.as_deref().map(filename).unwrap_or_else(||format!("{n}/10"))}else{draft.message.clone()};
                        let color=if draft.message.is_empty(){c.fg}else{Color32::LIGHT_RED};
                        let (status,response)=ui.allocate_exact_size(vec2((size.x-211.).max(35.),32.),Sense::hover());
                        let label=crate::card_summary::line(ui.painter(),&notice,FontId::proportional(12.),color,status.width(),0.);
                        ui.painter().galley(status.left_center()-vec2(0.,label.size().y*0.5),label,color);
                        response.on_hover_text(notice);
                        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                            let label=if busy{["Установка…","Installing…"][l]}else{["Создать тему","Create theme"][l]};
                            submit=ui.add_enabled(!busy&&!draft.name.trim().is_empty()&&(n==10||draft.archive.is_some()),controls::action(label,c.accent)).clicked();
                        });
                    });
                });
            });
        if !busy && (close || panel.should_close()) {
            return false;
        }
        if !busy {
            let files = ctx.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .filter_map(|v| v.path.clone())
                    .take(100)
                    .collect::<Vec<_>>()
            });
            if !files.is_empty() {
                draft.assign(files, target, l);
            }
            if choose && let Some(p) = workshop::pick_file("ZIP", &["zip"]) {
                draft.assign(vec![p], None, l);
            }
            #[cfg(any(not(target_os = "linux"), feature = "linux-webkit"))]
            if multiple && let Some(files) = workshop::pick_files(None) {
                draft.assign(files, None, l);
            }
            #[cfg(all(target_os = "linux", not(feature = "linux-webkit")))]
            if multiple {
                draft.message = [
                    "Перетащите файлы в окно.",
                    "Drop your files into the window.",
                ][l]
                    .into();
            }
            if submit {
                draft.start(ctx);
            }
        }
        self.creator = Some(draft);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn role_aliases_and_selected_slot() {
        for (path, expected) in [
            ("a l1 idle.png", 0),
            ("Fancy-L2-Done.webp", 5),
            ("master_complete.GIF", 8),
            ("image_background.webm", 9),
        ] {
            assert_eq!(guess(Path::new(path)), Some(expected));
        }
        assert!(guess(Path::new("l1_idle.mp4")).is_none());
        let mut editor = Creator::default();
        editor.assign(vec!["any name.APng".into()], Some(1), 0);
        editor.assign(vec!["bad.mp4".into()], Some(1), 0);
        assert_eq!(editor.files[1].as_deref(), Some(Path::new("any name.APng")));
        assert!(!editor.message.is_empty());
    }
}
