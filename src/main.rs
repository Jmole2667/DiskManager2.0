#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
use moledisk::{model,scan};
#[cfg(windows)] mod updater;
#[cfg(windows)] use std::time::Instant;
#[cfg(windows)] use moledisk::native;

use eframe::egui::{self, Color32, RichText, Sense, Vec2};
use model::{gib,Disk,Snapshot,Volume};
use scan::{Progress,ScanResult};
use std::{path::PathBuf,sync::{Arc,mpsc::{self,Receiver},atomic::{AtomicBool,Ordering}},time::Duration};

const BG:Color32=Color32::from_rgb(17,22,31);
const PANEL:Color32=Color32::from_rgb(25,33,45);
const ACCENT:Color32=Color32::from_rgb(81,204,190);
const MUTED:Color32=Color32::from_rgb(146,163,181);
const COLORS:[Color32;5]=[Color32::from_rgb(71,168,184),Color32::from_rgb(114,133,205),Color32::from_rgb(203,151,95),Color32::from_rgb(150,115,190),Color32::from_rgb(108,166,129)];

enum Tab { Disks, Space }
struct App {
    tab:Tab, snapshot:Option<Snapshot>, inventory_rx:Option<Receiver<Snapshot>>,
    scan_path:String, scan_rx:Option<Receiver<ScanResult>>, scan_result:Option<ScanResult>,
    progress:Arc<Progress>, cancel:Arc<AtomicBool>, filter:String,
    #[cfg(windows)] updates: Updates,
}
#[cfg(windows)]
struct Updates {
    dir: Option<PathBuf>,
    enabled: bool,
    next: Instant,
    worker: Option<Receiver<Result<Option<updater::Pending>, String>>>,
    pending: Option<updater::Pending>,
    status: String,
}
#[cfg(windows)]
impl Updates {
    fn new() -> Self {
        let dir = updater::installed_dir();
        let enabled = dir.as_ref().is_some_and(|p| !p.join("updates.disabled").exists());
        let status = if dir.is_none() { "Updates: installed standard-user copy only" } else if enabled { "Updates: automatic" } else { "Updates: off" };
        Self { dir, enabled, next: Instant::now(), worker: None, pending: None, status: status.into() }
    }
    fn tick(&mut self, ctx: &egui::Context, can_install: bool) {
        if let Some(rx) = &self.worker {
            match rx.try_recv() {
                Ok(Ok(Some(p))) => {
                    self.status = format!("v{} ready", p.version);
                    if self.enabled { self.pending = Some(p); }
                    self.worker = None;
                }
                Ok(Ok(None)) => { self.status = "Up to date".into(); self.worker = None; }
                Ok(Err(e)) => { self.status = format!("Update check failed: {e}"); self.worker = None; }
                Err(mpsc::TryRecvError::Disconnected) => { self.status = "Update worker ended".into(); self.worker = None; }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if !self.enabled { return; }
        if can_install && self.pending.is_some() { self.apply(ctx); }
        if self.worker.is_none() && self.pending.is_none() && Instant::now() >= self.next {
            self.next = Instant::now() + updater::INTERVAL;
            self.status = "Checking for updates…".into();
            let (tx, rx) = mpsc::channel();
            self.worker = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let result = updater::check().map_err(|e| e.to_string());
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
        ctx.request_repaint_after(Duration::from_secs(5));
    }
    fn apply(&mut self, ctx: &egui::Context) {
        if let Some(p) = self.pending.take() {
            match p.launch() {
                Ok(()) => { self.status = "Installing update…".into(); ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
                Err(e) => { self.status = format!("Update could not start: {e}"); }
            }
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, idle: bool) {
        if let Some(dir) = &self.dir {
            let mut enabled = self.enabled;
            if ui.checkbox(&mut enabled, "Auto-update").changed() {
                let flag = dir.join("updates.disabled");
                let result = if enabled {
                    match std::fs::remove_file(flag) {
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        r => r,
                    }
                } else { std::fs::write(flag, b"disabled") };
                match result {
                    Ok(()) => {
                        self.enabled = enabled;
                        self.next = Instant::now();
                        if !enabled { self.pending = None; }
                        self.status = if enabled { "Updates: automatic".into() } else { "Updates: off".into() };
                    }
                    Err(e) => self.status = format!("Could not save preference: {e}"),
                }
            }
        }
        ui.label(RichText::new(&self.status).color(MUTED).small());
        if self.enabled && self.pending.is_some() && ui.add_enabled(idle, egui::Button::new("Install & restart")).clicked() {
            self.apply(ctx);
        }
    }
}
impl App {
    fn new(cc:&eframe::CreationContext<'_>)->Self{
        let mut style=(*cc.egui_ctx.style()).clone();
        style.visuals=egui::Visuals::dark();style.visuals.panel_fill=BG;
        style.visuals.window_fill=PANEL;style.visuals.faint_bg_color=PANEL;
        style.visuals.selection.bg_fill=Color32::from_rgb(39,86,91);
        style.spacing.item_spacing=Vec2::new(11.0,10.0);
        cc.egui_ctx.set_style(style);
        let mut a=Self{tab:Tab::Disks,snapshot:None,inventory_rx:None,scan_path:String::new(),scan_rx:None,
            scan_result:None,progress:Arc::new(Progress::default()),cancel:Arc::new(AtomicBool::new(false)),filter:String::new(),
            #[cfg(windows)] updates: Updates::new(),};
        a.refresh(cc.egui_ctx.clone());a
    }
    fn refresh(&mut self,ctx:egui::Context){
        if self.inventory_rx.is_some(){return;}
        let(tx,rx)=mpsc::channel();self.inventory_rx=Some(rx);
        std::thread::spawn(move||{
            #[cfg(windows)] let snapshot=native::inventory();
            #[cfg(not(windows))] let snapshot=Snapshot{warnings:vec!["Physical inventory requires Windows.".into()],..Default::default()};
            let _=tx.send(snapshot);ctx.request_repaint();
        });
    }
    fn start_scan(&mut self,ctx:egui::Context){
        if self.scan_rx.is_some()||self.scan_path.trim().is_empty(){return;}
        self.scan_result=None;self.progress=Arc::new(Progress::default());self.cancel=Arc::new(AtomicBool::new(false));
        let p=self.progress.clone();let cancel=self.cancel.clone();let path=PathBuf::from(self.scan_path.trim());
        let (tx,rx)=mpsc::channel();self.scan_rx=Some(rx);
        std::thread::spawn(move||{let result=scan::scan(&path,p,cancel);let _=tx.send(result);ctx.request_repaint();});
    }
    fn poll(&mut self){
        if let Some(rx)=&self.inventory_rx { match rx.try_recv(){
            Ok(s)=>{self.snapshot=Some(s);self.inventory_rx=None;},
            Err(mpsc::TryRecvError::Disconnected)=>{self.inventory_rx=None;self.snapshot=Some(Snapshot{warnings:vec!["Inventory worker ended unexpectedly.".into()],..Default::default()});},
            Err(mpsc::TryRecvError::Empty)=>{}
        }}
        if let Some(rx)=&self.scan_rx {match rx.try_recv(){
            Ok(r)=>{self.scan_result=Some(r);self.scan_rx=None;},
            Err(mpsc::TryRecvError::Disconnected)=>{self.scan_rx=None;self.scan_result=Some(ScanResult{root_error:Some("Scan worker ended unexpectedly.".into()),..Default::default()});},
            Err(mpsc::TryRecvError::Empty)=>{}
        }}
    }
}

fn card(ui:&mut egui::Ui,body:impl FnOnce(&mut egui::Ui)){
    egui::Frame::new().fill(PANEL).corner_radius(egui::CornerRadius::same(10)).inner_margin(14).show(ui,body);
}
fn stat(ui:&mut egui::Ui,title:&str,value:String){ui.vertical(|ui|{ui.label(RichText::new(title).color(MUTED).small());ui.label(RichText::new(value).size(23.0).strong());});}
fn partition_bar(ui:&mut egui::Ui,disk:&Disk){
    if disk.length==0 || !disk.layout_known{
        ui.label(RichText::new("Partition map unavailable (not shown as unallocated).").color(MUTED));return;
    }
    let (rect,_)=ui.allocate_exact_size(Vec2::new(ui.available_width().max(100.0),36.0),Sense::hover());
    ui.painter().rect_filled(rect,6.0,Color32::from_rgb(44,52,62));
    for (i,p) in disk.partitions.iter().enumerate(){
        let start=(p.start as f64/disk.length as f64).clamp(0.0,1.0);
        let end=(p.start.saturating_add(p.length) as f64/disk.length as f64).clamp(0.0,1.0);
        if end<=start {continue;}
        let r=egui::Rect::from_min_max(egui::pos2(rect.left()+rect.width()*start as f32,rect.top()+2.0),egui::pos2(rect.left()+rect.width()*end as f32,rect.bottom()-2.0));
        ui.painter().rect_filled(r,2.0,COLORS[i%COLORS.len()]);
        if r.width()>56.0{ui.painter().text(r.center(),egui::Align2::CENTER_CENTER,format!("#{}",p.number),egui::FontId::proportional(13.0),Color32::WHITE);}
        ui.interact(r,ui.id().with((disk.number,p.number)),Sense::hover()).on_hover_text(format!("Partition {} • {}",p.number,gib(p.length)));
    }
}
fn volume_row(ui:&mut egui::Ui,v:&Volume)->bool{
    let title=if v.mounts.is_empty(){"No mount path".into()}else{v.mounts.join("  ")};
    let mut chosen=false;
    card(ui,|ui|{
        ui.horizontal(|ui|{
            ui.vertical(|ui|{ui.label(RichText::new(title).strong().size(17.0));ui.label(RichText::new(format!("{}  •  {}",if v.label.is_empty(){"Unlabelled"}else{&v.label},v.filesystem)).color(MUTED));});
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                if !v.mounts.is_empty(){chosen=ui.button("Analyse space").clicked();}
            });
        });
        if let (Some(total),Some(free))=(v.total,v.free){
            let used=total.saturating_sub(free);
            ui.add(egui::ProgressBar::new(if total>0{(used as f64/total as f64)as f32}else{0.0}).fill(ACCENT).desired_width(ui.available_width()));
            ui.label(format!("{} used  /  {} total   ·   {} free",gib(used),gib(total),gib(free)));
        }else{ui.label(RichText::new("Capacity unavailable").color(MUTED));}
        if !v.extents.is_empty(){
            ui.label(RichText::new(format!("Disk mapping: {}",v.extents.iter().map(|e|format!("{} ({} at {})",e.disk,gib(e.length),gib(e.start))).collect::<Vec<_>>().join(" · "))).color(MUTED).small());
        }
        ui.collapsing("Volume ID",|ui|{ui.monospace(&v.id);});
    });chosen
}
impl eframe::App for App{
    fn update(&mut self,ctx:&egui::Context,_frame:&mut eframe::Frame){
        self.poll();
        #[cfg(windows)] self.updates.tick(ctx, self.inventory_rx.is_none() && self.scan_rx.is_none() && self.scan_result.is_none());
        if self.inventory_rx.is_some() || self.scan_rx.is_some(){ctx.request_repaint_after(Duration::from_millis(150));}
        egui::SidePanel::left("navigation").exact_width(185.0).resizable(false).frame(egui::Frame::new().fill(PANEL).inner_margin(14)).show(ctx,|ui|{
            ui.add_space(8.0);ui.label(RichText::new("MOLE").size(25.0).strong().color(ACCENT));ui.label(RichText::new("DISK").size(25.0).strong());
            ui.add_space(16.0);
            if ui.selectable_label(matches!(self.tab,Tab::Disks),"  Disks & volumes").clicked(){self.tab=Tab::Disks;}
            if ui.selectable_label(matches!(self.tab,Tab::Space),"  Space analyser").clicked(){self.tab=Tab::Space;}
            ui.separator();
            ui.label(RichText::new("READ-ONLY").color(ACCENT).small());
            ui.label(RichText::new(concat!("Version ", env!("CARGO_PKG_VERSION"))).color(MUTED).small());
            #[cfg(windows)] self.updates.ui(ui, ctx, self.inventory_rx.is_none() && self.scan_rx.is_none());
        });
        egui::CentralPanel::default().show(ctx,|ui|{
            if matches!(self.tab,Tab::Disks){
                ui.horizontal(|ui|{
                    ui.heading("Storage overview");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                        if ui.add_enabled(self.inventory_rx.is_none(),egui::Button::new("Refresh")).clicked(){self.refresh(ctx.clone());}
                        if self.inventory_rx.is_some(){ui.spinner();}
                    });
                });
                let mut requested=None;
                if let Some(s)=&self.snapshot{
                    ui.horizontal(|ui|{
                        stat(ui,"Physical disks",s.disks.len().to_string());
                        ui.add_space(22.0);stat(ui,"Volumes",s.volumes.len().to_string());
                        ui.add_space(22.0);stat(ui,"Inventory latency",format!("{} ms",s.elapsed_ms));
                    });
                    for w in &s.warnings{ui.colored_label(Color32::LIGHT_YELLOW,w);}
                    egui::ScrollArea::vertical().show(ui,|ui|{
                        ui.label(RichText::new("Physical drives").size(17.0).strong());
                        for d in &s.disks {
                            card(ui,|ui|{
                                ui.horizontal(|ui|{ui.label(RichText::new(format!("Disk {}  ·  {}",d.number,d.model)).strong());ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{ui.label(if d.length>0{gib(d.length)}else{"Size unknown".into()});});});
                                partition_bar(ui,d);
                                if let Some(e)=&d.error{ui.colored_label(Color32::LIGHT_YELLOW,e);}
                                if d.layout_known {
                                    if d.partitions.is_empty(){ui.label("No recognised partitions reported.");}
                                    for p in &d.partitions{
                                        ui.horizontal(|ui|{
                                            ui.label(format!("#{} · {}",p.number,if p.name.is_empty(){&p.style}else{&p.name}));
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{ui.label(format!("{}  •  offset {}",gib(p.length),gib(p.start)));});
                                        });
                                    }
                                }
                            });
                        }
                        if s.disks.is_empty(){ui.label("No physical disks were discovered.");}
                        ui.add_space(8.0);
                        ui.label(RichText::new("Volumes").size(17.0).strong());
                        for v in &s.volumes{if volume_row(ui,v){requested=v.mounts.first().cloned();}}
                    });
                }else{
                    ui.add_space(25.0);ui.spinner();ui.label("Discovering drives in the background…");
                }
                if let Some(path)=requested{self.scan_path=path;self.tab=Tab::Space;self.start_scan(ctx.clone());}
            }else{
                ui.heading("Space analyser");
                ui.label(RichText::new("Logical file sizes • read-only • junctions and other reparse points skipped").color(MUTED));
                ui.horizontal(|ui|{
                    ui.add(egui::TextEdit::singleline(&mut self.scan_path).hint_text("C:\\ or C:\\Users\\…").desired_width((ui.available_width()-100.0).max(120.0)));
                    if self.scan_rx.is_some(){if ui.button("Cancel").clicked(){self.cancel.store(true,Ordering::Relaxed);}}
                    else if ui.button("Scan").clicked(){self.start_scan(ctx.clone());}
                });
                let p=&self.progress;
                ui.horizontal(|ui|{
                    stat(ui,"Files",p.files.load(Ordering::Relaxed).to_string());ui.add_space(12.0);
                    stat(ui,"Logical bytes",gib(p.bytes.load(Ordering::Relaxed)));ui.add_space(12.0);
                    stat(ui,"Access errors",p.denied.load(Ordering::Relaxed).to_string());
                });
                ui.label(RichText::new(format!("Skipped reparse points: {}",p.skipped.load(Ordering::Relaxed))).color(MUTED).small());
                if self.scan_rx.is_some(){ui.horizontal(|ui|{ui.spinner();ui.label(if self.cancel.load(Ordering::Relaxed){"Stopping scan…"}else{"Scanning in the background…"});});}
                if let Some(result)=&self.scan_result{
                    if let Some(e)=&result.root_error{ui.colored_label(Color32::LIGHT_RED,e);}
                    else{
                        ui.label(format!("{} in {} ms",if result.cancelled{"Partial scan (cancelled)"}else{"Scan finished"},result.elapsed_ms));
                        if p.denied.load(Ordering::Relaxed)>0||p.skipped.load(Ordering::Relaxed)>0{ui.colored_label(Color32::LIGHT_YELLOW,"Totals exclude inaccessible or skipped entries.");}
                        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filter top-level items"));
                        let max=result.nodes.first().map(|n|n.bytes).unwrap_or(1).max(1);
                        let term=self.filter.to_lowercase();
                        // Virtualised list: only paint rows visible in the viewport.
                        let rows:Vec<_>=result.nodes.iter().filter(|n|term.is_empty()||n.path.to_string_lossy().to_lowercase().contains(&term)).collect();
                        egui::ScrollArea::vertical().show_rows(ui,45.0,rows.len(),|ui,range|{
                            for i in range{
                                let n=rows[i];ui.horizontal(|ui|{
                                    let label=n.path.file_name().unwrap_or(n.path.as_os_str()).to_string_lossy();
                                    ui.vertical(|ui|{
                                        ui.set_width((ui.available_width()*0.58).max(100.0));
                                        ui.label(RichText::new(label.as_ref()).strong()).on_hover_text(n.path.to_string_lossy());
                                        ui.add(egui::ProgressBar::new((n.bytes as f64/max as f64)as f32).fill(COLORS[0]));
                                    });
                                    ui.vertical(|ui|{ui.label(gib(n.bytes));ui.label(RichText::new(format!("{} files · {} errors · {} skipped",n.files,n.errors,n.skipped)).color(MUTED).small());});
                                });
                            }
                        });
                    }
                }
            }
        });
    }
}
fn main()->eframe::Result<()>{
    let options=eframe::NativeOptions{viewport:egui::ViewportBuilder::default().with_inner_size([1080.0,720.0]).with_min_inner_size([760.0,480.0]),..Default::default()};
    eframe::run_native("MoleDisk",options,Box::new(|cc|Ok(Box::new(App::new(cc)))))
}
