#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
use moledisk::{model,scan,index,history,duplicates,health,cache,readbench,allocation,planner,export,operations};
#[cfg(windows)] mod updater;
#[cfg(windows)] use moledisk::native;
use eframe::egui::{self,Color32,RichText,Sense,Vec2};
use model::{gib,Disk,Snapshot,Volume};
use index::{Index,Engine};
use scan::Progress;
use std::{path::PathBuf,sync::{Arc,mpsc::{self,Receiver},atomic::{AtomicBool,Ordering}},time::{Duration,Instant}};

const BG:Color32=Color32::from_rgb(14,21,29);
const PANEL:Color32=Color32::from_rgb(24,35,47);
const BORDER:Color32=Color32::from_rgb(45,61,75);
const TEXT:Color32=Color32::from_rgb(227,237,243);
const ACCENT:Color32=Color32::from_rgb(81,204,190);
const MUTED:Color32=Color32::from_rgb(146,163,181);
const COLORS:[Color32;6]=[Color32::from_rgb(36,143,153),Color32::from_rgb(57,119,196),Color32::from_rgb(140,113,199),Color32::from_rgb(62,153,105),Color32::from_rgb(199,134,70),Color32::from_rgb(90,110,136)];

#[derive(Clone,Copy,PartialEq,Eq)]
enum Tab{Overview,Disks,Space,Search,History,Health,Allocation,Planner,Bench,Settings}
struct BenchResult{method:&'static str,ms:u128,files:u64,bytes:u64,errors:u64}
struct App {
    tab:Tab,snapshot:Option<Snapshot>,inventory_rx:Option<Receiver<Snapshot>>,
    scan_path:String,scan_rx:Option<Receiver<Index>>,scan_result:Option<Arc<Index>>,
    progress:Arc<Progress>,cancel:Arc<AtomicBool>,engine:Engine,folder:usize,child_sort:Vec<usize>,
    search_term:String,extension:String,min_mb:String,export_path:String,export_status:String,export_rx:Option<Receiver<Result<(),String>>>,search_rx:Option<Receiver<Vec<usize>>>,hits:Vec<usize>,
    dup_rx:Option<Receiver<duplicates::Report>>,dup_result:Option<duplicates::Report>,dup_cancel:Arc<AtomicBool>,
    health_rx:Option<Receiver<Vec<health::Health>>>,health_result:Vec<health::Health>,
    cache_path:Option<PathBuf>,cache_rx:Option<Receiver<Result<(Index,cache::Replay),String>>>,
    cache_save_rx:Option<Receiver<Result<(),String>>>,cache_status:String,cache_enabled:bool,cached:bool,watch_rx:Option<Receiver<Result<bool,String>>>,watch_next:Instant,watch_enabled:bool,
    map_drive:String,map_rx:Option<Receiver<Result<(String,allocation::Map),String>>>,map_result:Option<Result<(String,allocation::Map),String>>,map_cancel:Arc<AtomicBool>,
    plan_disk:String,plan_part:String,plan_size:String,plan_rx:Option<Receiver<Result<planner::Target,String>>>,plan_target:Option<Result<planner::Target,String>>,operation:usize,plan_value:String,plan_phrase:String,plan_confirm:bool,
    op_rx:Option<Receiver<Result<(),String>>>,op_status:String,
    read_rx:Option<Receiver<Result<readbench::ResultSet,String>>>,read_result:Option<Result<readbench::ResultSet,String>>,
    history:history::History,history_path:Option<PathBuf>,history_status:String,save_history:bool,
    bench_path:String,bench_rx:Option<Receiver<Vec<BenchResult>>>,bench_results:Vec<BenchResult>,bench_cancel:Arc<AtomicBool>,
    #[cfg(windows)] updates:Updates,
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
fn configure_theme(ctx:&egui::Context){
    // Select the app's theme independently of the Windows system theme.
        // Otherwise egui switches the text/style back to light on the next frame.
        ctx.set_theme(egui::Theme::Dark);
        let mut style=(*ctx.style()).clone();
        style.visuals=egui::Visuals::dark();style.visuals.panel_fill=BG;style.visuals.window_fill=PANEL;
        style.visuals.faint_bg_color=PANEL;style.visuals.selection.bg_fill=Color32::from_rgb(39,86,91);
        style.visuals.override_text_color=Some(TEXT);
        style.visuals.extreme_bg_color=Color32::from_rgb(11,18,25);
        style.visuals.widgets.inactive.bg_fill=Color32::from_rgb(33,48,60);
        style.visuals.widgets.inactive.weak_bg_fill=Color32::from_rgb(33,48,60);
        style.visuals.widgets.hovered.bg_fill=Color32::from_rgb(43,68,78);
        style.visuals.widgets.hovered.weak_bg_fill=Color32::from_rgb(43,68,78);
        style.visuals.widgets.active.bg_fill=Color32::from_rgb(43,86,88);
        style.visuals.widgets.active.weak_bg_fill=Color32::from_rgb(43,86,88);
        style.visuals.widgets.inactive.fg_stroke.color=TEXT;
        style.visuals.widgets.hovered.fg_stroke.color=Color32::WHITE;
        style.visuals.widgets.noninteractive.fg_stroke.color=TEXT;
        style.visuals.window_stroke=egui::Stroke::new(1.0_f32,BORDER);
        style.spacing.item_spacing=Vec2::new(10.0,10.0);
        style.spacing.button_padding=Vec2::new(10.0,6.0);
        style.text_styles.insert(egui::TextStyle::Heading,egui::FontId::proportional(25.0));
        style.text_styles.insert(egui::TextStyle::Body,egui::FontId::proportional(15.0));
        style.text_styles.insert(egui::TextStyle::Button,egui::FontId::proportional(14.0));
        style.text_styles.insert(egui::TextStyle::Small,egui::FontId::proportional(12.0));
        ctx.set_style(style);
}

#[cfg(test)]
mod ui_tests{
    use super::*;
    fn luminance(c:Color32)->f32{
        let f=|x:u8|{let n=x as f32/255.0;if n<=0.04045{n/12.92}else{((n+0.055)/1.055).powf(2.4)}};
        0.2126*f(c.r())+0.7152*f(c.g())+0.0722*f(c.b())
    }
    #[test]fn theme_and_contrast(){
        let ctx=egui::Context::default();ctx.set_theme(egui::Theme::Light);configure_theme(&ctx);
        let style=ctx.style();assert!(style.visuals.dark_mode);assert_eq!(style.visuals.panel_fill,BG);
        assert_eq!(style.visuals.override_text_color,Some(TEXT));
        for fg in [TEXT,MUTED,ACCENT]{for bg in [BG,PANEL]{assert!((luminance(fg)+0.05)/(luminance(bg)+0.05)>4.5);}}
    }
}
impl App{
    fn new(cc:&eframe::CreationContext<'_>)->Self{
        configure_theme(&cc.egui_ctx);
        let history_path=history::data_dir().map(|p|p.join("history.json"));
        let (history,history_status)=match history_path.as_deref().map(history::History::load){
            Some(Ok(h))=>(h,String::new()),Some(Err(e))=>(history::History::default(),format!("History unavailable: {e}")),
            None=>(history::History::default(),"No local data directory".into()),
        };
        let save_history=history_path.as_ref().and_then(|p|p.parent()).is_some_and(|p|!p.join("history.disabled").exists());
        let cache_path=history::data_dir().map(|p|p.join("index.bin"));
        let cache_enabled=cache_path.as_ref().and_then(|p|p.parent()).is_some_and(|p|p.join("index.enabled").exists());
        let mut a=Self{tab:Tab::Overview,snapshot:None,inventory_rx:None,scan_path:String::new(),scan_rx:None,scan_result:None,
            progress:Arc::new(Progress::default()),cancel:Arc::new(AtomicBool::new(false)),engine:Engine::Auto,folder:0,child_sort:vec![],
            search_term:String::new(),extension:String::new(),export_path:String::new(),export_status:String::new(),export_rx:None,min_mb:"0".into(),search_rx:None,hits:vec![],dup_rx:None,dup_result:None,dup_cancel:Arc::new(AtomicBool::new(false)),health_rx:None,health_result:vec![],cache_path,cache_rx:None,cache_save_rx:None,cache_status:String::new(),cache_enabled,cached:false,watch_rx:None,watch_next:Instant::now()+Duration::from_secs(30),watch_enabled:false,read_rx:None,read_result:None,history,history_path,history_status,save_history,
            map_drive:"C:".into(),map_rx:None,map_result:None,map_cancel:Arc::new(AtomicBool::new(false)),
            plan_disk:"0".into(),plan_part:"1".into(),plan_size:String::new(),plan_rx:None,plan_target:None,operation:0,plan_value:String::new(),plan_phrase:String::new(),plan_confirm:false,op_rx:None,op_status:String::new(),
            bench_path:String::new(),bench_rx:None,bench_results:vec![],bench_cancel:Arc::new(AtomicBool::new(false)),
            #[cfg(windows)] updates:Updates::new(),};
        a.refresh(cc.egui_ctx.clone());if a.cache_enabled{a.load_cache(cc.egui_ctx.clone());}a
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
        if self.op_rx.is_some()||self.scan_rx.is_some()||self.bench_rx.is_some()||self.dup_rx.is_some()||self.cache_rx.is_some()||self.read_rx.is_some()||self.scan_path.trim().is_empty(){return;}
        self.watch_rx=None;self.scan_result=None;self.cached=false;self.dup_result=None;self.hits.clear();self.search_rx=None;self.folder=0;self.child_sort.clear();
        self.progress=Arc::new(Progress::default());self.cancel=Arc::new(AtomicBool::new(false));
        let p=self.progress.clone();let cancel=self.cancel.clone();let path=PathBuf::from(self.scan_path.trim());
        let engine=self.engine;let(tx,rx)=mpsc::channel();self.scan_rx=Some(rx);
        std::thread::spawn(move||{let result=index::build(&path,engine,p,cancel);let _=tx.send(result);ctx.request_repaint();});
    }
    fn set_folder(&mut self,id:usize){
        self.folder=id;self.child_sort.clear();
        if let Some(i)=&self.scan_result{
            self.child_sort=i.children(id).collect();
            self.child_sort.sort_unstable_by(|a,b|i.items[*b].logical.cmp(&i.items[*a].logical).then(a.cmp(b)));
        }
    }
    fn search(&mut self,ctx:egui::Context){
        let Some(i)=self.scan_result.clone()else{return;};
        if self.search_rx.is_some(){return;}
        let query=self.search_term.clone();let ext=self.extension.clone();let min=self.min_mb.parse::<u64>().unwrap_or(0).saturating_mul(1024*1024);
        let(tx,rx)=mpsc::channel();self.search_rx=Some(rx);self.hits.clear();
        std::thread::spawn(move||{let found=i.search_filtered(&query,&ext,min,100_000);let _=tx.send(found);ctx.request_repaint();});
    }
    fn export_search(&mut self,ctx:egui::Context){
        if self.export_rx.is_some()||self.search_rx.is_some()||self.hits.is_empty(){return;}
        let Some(i)=self.scan_result.clone()else{return;};
        let path=PathBuf::from(self.export_path.trim());let rows=self.hits.clone();let stale=self.cached;
        let(tx,rx)=mpsc::channel();self.export_rx=Some(rx);self.export_status="Writing local CSV…".into();
        std::thread::spawn(move||{let _=tx.send(export::save(&i,&rows,&path,stale).map_err(|e|e.to_string()));ctx.request_repaint();});
    }
    fn verify_duplicates(&mut self,ctx:egui::Context){
        let Some(i)=self.scan_result.clone()else{return;};
        if self.op_rx.is_some()||self.cached||self.dup_rx.is_some()||self.scan_rx.is_some()||self.bench_rx.is_some()||self.cache_rx.is_some()||self.read_rx.is_some(){return;}
        let min=self.min_mb.parse::<u64>().unwrap_or(1).saturating_mul(1024*1024).max(1);
        self.dup_cancel=Arc::new(AtomicBool::new(false));let cancel=self.dup_cancel.clone();
        let(tx,rx)=mpsc::channel();self.dup_rx=Some(rx);self.dup_result=None;
        std::thread::spawn(move||{let v=duplicates::verify(&i,min,&cancel);let _=tx.send(v);ctx.request_repaint();});
    }
    fn refresh_health(&mut self,ctx:egui::Context){
        if self.health_rx.is_some(){return;}
        let Some(snapshot)=&self.snapshot else{return;};
        let numbers:Vec<_>=snapshot.disks.iter().map(|d|d.number).collect();
        let(tx,rx)=mpsc::channel();self.health_rx=Some(rx);
        std::thread::spawn(move||{
            #[cfg(windows)] let results:Vec<_>={use rayon::prelude::*;numbers.into_par_iter().map(native::health).collect()};
            #[cfg(not(windows))] let results:Vec<health::Health>=numbers.into_iter().map(|number|health::Health{number,error:Some("Windows required".into()),..Default::default()}).collect();
            let _=tx.send(results);ctx.request_repaint();
        });
    }
    fn save_cache(&mut self,ctx:egui::Context){
        if self.op_rx.is_some()||self.cache_save_rx.is_some()||self.cached{return;}
        let(Some(path),Some(i))=(self.cache_path.clone(),self.scan_result.clone())else{return;};
        let(tx,rx)=mpsc::channel();self.cache_save_rx=Some(rx);self.cache_status="Saving local index…".into();
        std::thread::spawn(move||{let r=cache::save(&path,&i).map_err(|e|e.to_string());let _=tx.send(r);ctx.request_repaint();});
    }
    fn load_cache(&mut self,ctx:egui::Context){
        if self.op_rx.is_some()||self.cache_rx.is_some()||self.scan_rx.is_some()||self.dup_rx.is_some()||self.cache_save_rx.is_some()||self.bench_rx.is_some()||self.read_rx.is_some(){return;}
        let Some(path)=self.cache_path.clone()else{return;};if !path.exists(){self.cache_status="No saved index".into();return;}
        self.watch_rx=None;let(tx,rx)=mpsc::channel();self.cache_rx=Some(rx);self.cache_status="Loading and validating saved index…".into();
        std::thread::spawn(move||{
            let r=(||{let mut i=cache::load(&path).map_err(|e|e.to_string())?;
                let replay=cache::replay(&mut i,&AtomicBool::new(false)).map_err(|e|e.to_string())?;
                Ok((i,replay))})();
            let _=tx.send(r);ctx.request_repaint();
        });
    }
    fn watch_index(&mut self,ctx:&egui::Context){
        if !self.watch_enabled||self.cached||self.watch_rx.is_some()||self.scan_rx.is_some()||self.cache_rx.is_some(){return;}
        if Instant::now()<self.watch_next{ctx.request_repaint_after(self.watch_next.saturating_duration_since(Instant::now()));return;}
        self.watch_next=Instant::now()+Duration::from_secs(30);
        #[cfg(windows)] {
            let Some(i)=&self.scan_result else{return;};
            let (Some(old),Some(volume))=(i.journal,i.volume_id.clone())else{return;};
            let root=i.root.clone();let(tx,rx)=mpsc::channel();self.watch_rx=Some(rx);let ctx=ctx.clone();
            std::thread::spawn(move||{
                let r=native::root_journal(&root).map(|(v,c)|v!=volume||!old.can_resume(c)||c.next!=old.next).map_err(|e|e.to_string());
                let _=tx.send(r);ctx.request_repaint();
            });
        }
        ctx.request_repaint_after(Duration::from_secs(30));
    }
    fn read_benchmark(&mut self,ctx:egui::Context){
        if self.op_rx.is_some()||self.read_rx.is_some()||self.bench_rx.is_some()||self.scan_rx.is_some()||self.dup_rx.is_some()||self.cache_rx.is_some(){return;}
        self.bench_cancel=Arc::new(AtomicBool::new(false));let cancel=self.bench_cancel.clone();
        let path=PathBuf::from(self.bench_path.trim());let(tx,rx)=mpsc::channel();self.read_rx=Some(rx);self.read_result=None;
        std::thread::spawn(move||{let r=readbench::run(&path,1024*1024*1024,&cancel).map_err(|e|e.to_string());let _=tx.send(r);ctx.request_repaint();});
    }
    fn benchmark(&mut self,ctx:egui::Context){
        if self.op_rx.is_some()||self.bench_rx.is_some()||self.scan_rx.is_some()||self.dup_rx.is_some()||self.read_rx.is_some()||self.cache_rx.is_some()||self.bench_path.trim().is_empty(){return;}
        let path=PathBuf::from(self.bench_path.trim());
        self.bench_cancel=Arc::new(AtomicBool::new(false));let cancel=self.bench_cancel.clone();
        let(tx,rx)=mpsc::channel();self.bench_rx=Some(rx);self.bench_results.clear();
        std::thread::spawn(move||{
            let mut results=vec![];
            for (e,name) in [(Engine::Walker,"Portable walker"),(Engine::Auto,"Native batches / fallback")]{
                if cancel.load(Ordering::Relaxed){break;}
                let i=index::build(&path,e,Arc::new(Progress::default()),cancel.clone());
                if !i.cancelled && i.error.is_none(){if let Some(n)=i.items.first(){results.push(BenchResult{method:name,ms:i.elapsed_ms,files:n.files,bytes:n.logical,errors:i.denied});}}
            }
            let _=tx.send(results);ctx.request_repaint();
        });
    }
    fn start_map(&mut self,ctx:egui::Context){
        if self.map_rx.is_some()||self.op_rx.is_some(){return;}
        let drive=self.map_drive.trim().to_owned();self.map_cancel=Arc::new(AtomicBool::new(false));
        let cancel=self.map_cancel.clone();let(tx,rx)=mpsc::channel();self.map_rx=Some(rx);self.map_result=None;
        std::thread::spawn(move||{
            #[cfg(windows)] let r=native::allocation_map(&drive,&cancel).map(|m|(drive,m)).map_err(|e|e.to_string());
            #[cfg(not(windows))] let r=Err("Windows volume access required".into());
            let _=tx.send(r);ctx.request_repaint();
        });
    }
    fn query_plan(&mut self,ctx:egui::Context){
        if self.plan_rx.is_some()||self.op_rx.is_some(){return;}
        let(Ok(disk),Ok(part))=(self.plan_disk.trim().parse::<u32>(),self.plan_part.trim().parse::<u32>())else{
            self.plan_target=Some(Err("Enter numeric disk and partition numbers".into()));return;
        };
        let(tx,rx)=mpsc::channel();self.plan_rx=Some(rx);self.plan_target=None;self.plan_size.clear();self.plan_value.clear();self.plan_phrase.clear();self.plan_confirm=false;
        std::thread::spawn(move||{let _=tx.send(planner::query(disk,part).map_err(|e|e.to_string()));ctx.request_repaint();});
    }
    fn map_ui(&mut self,ui:&mut egui::Ui,ctx:&egui::Context){
        ui.heading("Volume allocation");
        ui.label("Filesystem cluster occupancy, not physical NAND placement. Live volume changes can affect the result; administrator access may be required.");
        ui.horizontal(|ui|{
            ui.label("Drive letter");ui.add(egui::TextEdit::singleline(&mut self.map_drive).desired_width(90.0));
            if self.map_rx.is_some(){ui.spinner();if ui.button("Cancel").clicked(){self.map_cancel.store(true,Ordering::Relaxed);}}
            else if ui.button("Read allocation map").clicked(){self.start_map(ctx.clone());}
        });
        if let Some(result)=&self.map_result{match result{
            Err(e)=>{ui.colored_label(Color32::LIGHT_YELLOW,e);},
            Ok((drive,m))=>{
                let used=m.bins.iter().map(|b|b.allocated).sum::<u64>();
                ui.horizontal_wrapped(|ui|{stat(ui,"Volume",drive.clone());stat(ui,"Allocated",format!("{:.1}%",100.0*used as f64/m.total as f64));stat(ui,"Clusters",m.total.to_string());stat(ui,"Elapsed",format!("{} ms",m.elapsed_ms));});
                let w=(ui.available_width()/16.0).max(12.0);let cell=w.min(44.0);
                let(rect,_)=ui.allocate_exact_size(Vec2::new(cell*16.0,cell*16.0),Sense::hover());
                for(k,b)in m.bins.iter().enumerate(){
                    let r=egui::Rect::from_min_size(rect.min+Vec2::new((k%16)as f32*cell,(k/16)as f32*cell),Vec2::splat(cell)).shrink(1.5);
                    let f=if b.clusters>0{b.allocated as f32/b.clusters as f32}else{0.0};
                    let color=if b.clusters==0{BG}else{Color32::from_rgb((42.0+39.0*f)as u8,(51.0+153.0*f)as u8,(64.0+126.0*f)as u8)};
                    ui.painter().rect_filled(r,2.0,color);
                    ui.interact(r,ui.id().with(("cluster",k)),Sense::hover()).on_hover_text(format!("Range {} · {} / {} clusters allocated",k+1,b.allocated,b.clusters));
                }
                ui.label(RichText::new("Dark = free        Teal = allocated        Blank = outside volume").color(MUTED));
            }
        }}
    }
    fn launch_operation(&mut self,r:operations::Request,ctx:egui::Context){
        if self.op_rx.is_some()||self.scan_rx.is_some()||self.bench_rx.is_some()||self.read_rx.is_some()||self.dup_rx.is_some()||self.map_rx.is_some()||self.cache_rx.is_some()||self.cache_save_rx.is_some(){return;}
        if !self.plan_confirm{return;}
        self.plan_confirm=false;self.plan_target=None;self.op_status="Waiting for administrator approval and provider verification…".into();
        self.watch_rx=None;self.cached=self.scan_result.is_some();self.cache_status="Partition operation requested; refresh scan to verify current contents.".into();self.hits.clear();self.dup_result=None;self.search_rx=None;
        let(tx,rx)=mpsc::channel();self.op_rx=Some(rx);
        std::thread::spawn(move||{let _=tx.send(operations::launch(&r).map_err(|e|e.to_string()));ctx.request_repaint();});
    }
    fn planner_ui(&mut self,ui:&mut egui::Ui,ctx:&egui::Context){
        ui.heading("Partition operations");
        ui.label("Healthy, unencrypted, non-system GPT NTFS data partitions only. Windows validates changes; every request requires elevation and a second confirmation.");
        if !self.op_status.is_empty(){ui.label(&self.op_status);}
        if self.op_rx.is_some(){ui.spinner();return;}
        ui.horizontal_wrapped(|ui|{
            ui.label("Disk");ui.add(egui::TextEdit::singleline(&mut self.plan_disk).desired_width(64.0));
            ui.label("Partition");ui.add(egui::TextEdit::singleline(&mut self.plan_part).desired_width(64.0));
            if ui.add_enabled(self.plan_rx.is_none(),egui::Button::new("Query partition")).clicked(){self.query_plan(ctx.clone());}
            if self.plan_rx.is_some(){ui.spinner();}
        });
        if let Some(result)=self.plan_target.clone(){match result{
            Err(e)=>{ui.colored_label(Color32::LIGHT_YELLOW,e);},
            Ok(t)=>{card(ui,|ui|{
                ui.heading(format!("Disk {} / Partition {} · {}",t.disk_number,t.partition_number,t.model));
                ui.label(format!("Offset {} · Current size {}",gib(t.offset),gib(t.size)));
                ui.label(RichText::new(format!("Disk ID: {}
Partition ID: {}",t.disk_id,t.partition_id)).small().color(MUTED));
                if t.blocked{ui.colored_label(Color32::LIGHT_YELLOW,format!("Blocked: {}",t.reason));return;}
                if !t.reason.is_empty(){ui.colored_label(Color32::LIGHT_YELLOW,&t.reason);}
                if ui.horizontal_wrapped(|ui|{
                    ui.selectable_value(&mut self.operation,0,"Resize").changed()|
                    ui.selectable_value(&mut self.operation,1,"Label").changed()|
                    ui.selectable_value(&mut self.operation,2,"Drive letter").changed()|
                    ui.selectable_value(&mut self.operation,3,"Create after").changed()|
                    ui.selectable_value(&mut self.operation,4,"Format").changed()|
                    ui.selectable_value(&mut self.operation,5,"Delete").changed()
                }).inner{self.plan_confirm=false;self.plan_value.clear();self.plan_phrase.clear();self.plan_size.clear();}
                let mut request=None;
                if self.operation==0{if let(Some(min),Some(max))=(t.minimum,t.maximum){
                    ui.label(format!("Windows supports {} to {}",gib(min),gib(max)));
                    ui.horizontal(|ui|{ui.label("Proposed size in MiB");if ui.add(egui::TextEdit::singleline(&mut self.plan_size).desired_width(110.0)).changed(){self.plan_confirm=false;}});
                    if let Some(bytes)=self.plan_size.parse::<u64>().ok().and_then(|x|x.checked_mul(1024*1024)){
                        match planner::resize(&t,bytes){
                            Ok(p)=>{ui.label(RichText::new(format!("{:?} by {} → {}",p.direction,gib(p.delta),gib(p.size))).strong().color(ACCENT));request=Some(operations::Request{target:t.clone(),operation:operations::Operation::Resize(p.size)});},
                            Err(e)=>{ui.colored_label(Color32::LIGHT_YELLOW,e.to_string());}
                        }
                    }
                }else{ui.label("No supported resize range.");}}
                else if self.operation==1||self.operation==2{
                    ui.horizontal(|ui|{ui.label(if self.operation==1{"New volume label"}else{"New letter (D–Z)"});
                        if ui.add(egui::TextEdit::singleline(&mut self.plan_value).desired_width(160.0)).changed(){self.plan_confirm=false;}});
                    if self.operation==1{request=Some(operations::Request{target:t.clone(),operation:operations::Operation::Label(self.plan_value.clone())});}
                    else if self.plan_value.len()==1{request=Some(operations::Request{target:t.clone(),operation:operations::Operation::Letter(self.plan_value.chars().next().unwrap().to_ascii_uppercase())});}
                }
                else if self.operation==3{
                    ui.label("Create a new NTFS volume immediately after the selected partition, only if Windows verifies contiguous unallocated space.");
                    ui.horizontal(|ui|{
                        ui.label("Size MiB");if ui.add(egui::TextEdit::singleline(&mut self.plan_size).desired_width(80.0)).changed(){self.plan_confirm=false;}
                        ui.label("Label");if ui.add(egui::TextEdit::singleline(&mut self.plan_value).desired_width(150.0)).changed(){self.plan_confirm=false;}
                    });
                    if let Some(size)=self.plan_size.parse::<u64>().ok().and_then(|s|s.checked_mul(1024*1024)){
                        request=Some(operations::Request{target:t.clone(),operation:operations::Operation::Create{size,label:self.plan_value.clone()}});
                    }
                }else{
                    let keyword=if self.operation==4{"FORMAT"}else{"DELETE"};
                    ui.colored_label(Color32::LIGHT_RED,"PERMANENT DATA LOSS: all existing files on this exact partition will be lost. No undo.");
                    if self.operation==4{
                        ui.horizontal(|ui|{ui.label("New NTFS label");if ui.add(egui::TextEdit::singleline(&mut self.plan_value).desired_width(150.0)).changed(){self.plan_confirm=false;}});
                    }
                    let phrase=operations::destructive_phrase(&t,keyword);
                    ui.label(format!("Type exactly: {phrase}"));
                    if ui.add(egui::TextEdit::singleline(&mut self.plan_phrase).desired_width(300.0)).changed(){self.plan_confirm=false;}
                    if self.plan_phrase==phrase{
                        let operation=if self.operation==4{operations::Operation::Format{label:self.plan_value.clone(),confirmation:self.plan_phrase.clone()}}else{operations::Operation::Delete{confirmation:self.plan_phrase.clone()}};
                        request=Some(operations::Request{target:t.clone(),operation});
                    }
                }
                if let Some(r)=request{match r.validate(){
                    Ok(())=>{
                        ui.colored_label(Color32::LIGHT_YELLOW,"Back up data first. Resizing can cause data loss if interrupted; changing a letter can break shortcuts.");
                        ui.checkbox(&mut self.plan_confirm,"I verified the exact target, made a backup and understand the consequences");
                        let idle=self.scan_rx.is_none()&&self.bench_rx.is_none()&&self.read_rx.is_none()&&self.dup_rx.is_none()&&self.map_rx.is_none()&&self.cache_rx.is_none()&&self.cache_save_rx.is_none();
                        if ui.add_enabled(self.plan_confirm&&idle,egui::Button::new("Review & request administrator approval")).clicked(){self.launch_operation(r,ctx.clone());}
                    },
                    Err(e)=>{ui.colored_label(Color32::LIGHT_YELLOW,e.to_string());}
                }}
            });}
        }}
    }
    fn poll(&mut self,ctx:&egui::Context){
        if let Some(rx)=&self.op_rx{match rx.try_recv(){
            Ok(r)=>{self.op_status=match r{Ok(())=>"Windows verified the change.".into(),Err(e)=>e};self.op_rx=None;self.refresh(ctx.clone());},
            Err(mpsc::TryRecvError::Disconnected)=>{self.op_status="Operation status unavailable. Inspect Disk Management before retrying.".into();self.op_rx=None;},
            Err(mpsc::TryRecvError::Empty)=>{}
        }}
        if let Some(rx)=&self.export_rx{match rx.try_recv(){Ok(r)=>{self.export_status=match r{Ok(())=>"CSV saved (existing files never replaced)".into(),Err(e)=>format!("CSV export failed: {e}")};self.export_rx=None;},Err(mpsc::TryRecvError::Disconnected)=>{self.export_rx=None;},Err(mpsc::TryRecvError::Empty)=>{}}}
        if let Some(rx)=&self.map_rx{match rx.try_recv(){Ok(r)=>{self.map_result=Some(r);self.map_rx=None;},Err(mpsc::TryRecvError::Disconnected)=>{self.map_rx=None;},Err(mpsc::TryRecvError::Empty)=>{}}}
        if let Some(rx)=&self.plan_rx{match rx.try_recv(){Ok(r)=>{self.plan_target=Some(r);self.plan_rx=None;},Err(mpsc::TryRecvError::Disconnected)=>{self.plan_rx=None;},Err(mpsc::TryRecvError::Empty)=>{}}}
        if let Some(rx)=&self.inventory_rx{match rx.try_recv(){
            Ok(s)=>{self.snapshot=Some(s);self.inventory_rx=None;},
            Err(mpsc::TryRecvError::Disconnected)=>{self.inventory_rx=None;self.snapshot=Some(Snapshot{warnings:vec!["Inventory worker ended.".into()],..Default::default()});},
            Err(mpsc::TryRecvError::Empty)=>{}
        }}
        if let Some(rx)=&self.scan_rx{match rx.try_recv(){
            Ok(i)=>{
                if self.save_history{
                    self.history.record(&i);
                    if let Some(path)=&self.history_path{if let Err(e)=self.history.save(path){self.history_status=format!("Could not save history: {e}");}}
                }
                if self.bench_path.is_empty(){self.bench_path=self.scan_path.clone();}
                self.scan_result=Some(Arc::new(i));self.cached=false;self.scan_rx=None;self.set_folder(0);if self.cache_enabled{self.save_cache(ctx.clone());}
            },
            Err(mpsc::TryRecvError::Disconnected)=>{self.scan_rx=None;self.scan_result=Some(Arc::new(Index{error:Some("Scan worker ended.".into()),..Default::default()}));},
            Err(mpsc::TryRecvError::Empty)=>{}
        }}
        if let Some(rx)=&self.search_rx{match rx.try_recv(){
            Ok(v)=>{self.hits=v;self.search_rx=None;},Err(mpsc::TryRecvError::Disconnected)=>{self.search_rx=None;},Err(mpsc::TryRecvError::Empty)=>{}
        }}
        if let Some(rx)=&self.watch_rx{match rx.try_recv(){
            Ok(Ok(false))=>{self.watch_rx=None;},Ok(Ok(true))|Ok(Err(_))=>{
                self.watch_rx=None;self.cached=true;self.cache_status="Volume changed or journal unavailable; rescan or reconcile saved index".into();
            },Err(mpsc::TryRecvError::Disconnected)=>{self.watch_rx=None;},Err(mpsc::TryRecvError::Empty)=>{}
        }}
        if let Some(rx)=&self.cache_rx{match rx.try_recv(){
            Ok(Ok((i,replay)))=>{
                self.cached=replay==cache::Replay::FullScanRequired;
                self.cache_status=match replay{cache::Replay::Unchanged=>"Journal verified: no changes".into(),cache::Replay::Updated(n)=>format!("Journal refreshed {n} files"),cache::Replay::FullScanRequired=>"Saved snapshot (stale): a full rescan is required".into()};
                self.scan_path=i.root.to_string_lossy().into_owned();self.search_rx=None;self.hits.clear();self.dup_result=None;
                self.progress=Arc::new(Progress::default());
                if let Some(root)=i.items.first(){self.progress.files.store(root.files,Ordering::Relaxed);self.progress.bytes.store(root.logical,Ordering::Relaxed);}
                self.progress.denied.store(i.denied,Ordering::Relaxed);self.progress.skipped.store(i.skipped,Ordering::Relaxed);
                self.scan_result=Some(Arc::new(i));self.cache_rx=None;self.set_folder(0);
                if !self.cached && self.cache_enabled{self.save_cache(ctx.clone());}
            },
            Ok(Err(e))=>{self.cache_status=format!("Cache unavailable: {e}");self.cache_rx=None;},
            Err(mpsc::TryRecvError::Disconnected)=>{self.cache_status="Cache worker ended".into();self.cache_rx=None;},Err(mpsc::TryRecvError::Empty)=>{}
        }}
        if let Some(rx)=&self.cache_save_rx{match rx.try_recv(){
            Ok(Ok(()))=>{self.cache_status="Local index saved".into();self.cache_save_rx=None;},
            Ok(Err(e))=>{self.cache_status=format!("Cache save failed: {e}");self.cache_save_rx=None;},
            Err(mpsc::TryRecvError::Disconnected)=>{self.cache_save_rx=None;},Err(mpsc::TryRecvError::Empty)=>{}
        }}
        if let Some(rx)=&self.read_rx{match rx.try_recv(){
            Ok(r)=>{self.read_result=Some(r);self.read_rx=None;},Err(mpsc::TryRecvError::Disconnected)=>{self.read_rx=None;},Err(mpsc::TryRecvError::Empty)=>{}
        }}
        if let Some(rx)=&self.dup_rx{match rx.try_recv(){
            Ok(r)=>{self.dup_result=Some(r);self.dup_rx=None;},Err(mpsc::TryRecvError::Disconnected)=>{self.dup_rx=None;},Err(mpsc::TryRecvError::Empty)=>{}
        }}
        if let Some(rx)=&self.health_rx{match rx.try_recv(){
            Ok(r)=>{self.health_result=r;self.health_rx=None;},Err(mpsc::TryRecvError::Disconnected)=>{self.health_rx=None;},Err(mpsc::TryRecvError::Empty)=>{}
        }}
        if let Some(rx)=&self.bench_rx{match rx.try_recv(){
            Ok(v)=>{self.bench_results=v;self.bench_rx=None;},Err(mpsc::TryRecvError::Disconnected)=>{self.bench_rx=None;},Err(mpsc::TryRecvError::Empty)=>{}
        }}
    }
    fn disks(&mut self,ui:&mut egui::Ui,ctx:&egui::Context){
        ui.horizontal(|ui|{
            ui.heading(if self.tab==Tab::Overview{"Storage overview"}else{"Disks & partitions"});
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                if ui.add_enabled(self.inventory_rx.is_none(),egui::Button::new("Refresh")).clicked(){self.refresh(ctx.clone());}
                if self.inventory_rx.is_some(){ui.spinner();}
            });
        });
        let Some(s)=&self.snapshot else{ui.spinner();ui.label("Discovering storage…");return;};
        let total=s.disks.iter().map(|d|d.length).fold(0u64,u64::saturating_add);
        let free=s.volumes.iter().filter(|v|!v.mounts.is_empty()).filter_map(|v|v.free).fold(0u64,u64::saturating_add);
        let capacity=if s.disks.is_empty()||total==0{"Unknown".into()}else if s.disks.iter().any(|d|d.length==0){format!("{} known",gib(total))}else{gib(total)};
        let free=if s.volumes.iter().any(|v|!v.mounts.is_empty()&&v.free.is_some()){gib(free)}else{"Unknown".into()};
        card(ui,|ui|{ui.columns(4,|cols|{
            stat(&mut cols[0],"Disk capacity",capacity);stat(&mut cols[1],"Mounted free space",free);
            stat(&mut cols[2],"Physical disks",s.disks.len().to_string());stat(&mut cols[3],"Volumes",s.volumes.len().to_string());
        });});
        ui.label(RichText::new(format!("Inventory refreshed in {} ms",s.elapsed_ms)).small().color(MUTED));
        for warning in &s.warnings{ui.colored_label(Color32::LIGHT_YELLOW,warning);}
        let mut request=None;let mut manage=None;
        egui::ScrollArea::vertical().show(ui,|ui|{
            for d in &s.disks{card(ui,|ui|{
                ui.horizontal(|ui|{ui.label(RichText::new(format!("Disk {}  ·  {}",d.number,d.model)).strong());ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{ui.label(if d.length>0{gib(d.length)}else{"Size unknown".into()});});});
                if d.layout_known{partition_bar(ui,d);}else{
                    mapped_volume_bar(ui,d,&s.volumes);
                    ui.label(RichText::new("Full partition layout unavailable; showing mapped volume extents only.").small().color(MUTED));
                }
                if let Some(e)=&d.error{ui.colored_label(Color32::LIGHT_YELLOW,e);}
                if self.tab==Tab::Disks && d.layout_known{
                    for p in &d.partitions{ui.horizontal(|ui|{ui.label(format!("#{} · {}",p.number,if p.name.is_empty(){&p.style}else{&p.name}));ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{if ui.button("Manage").clicked(){manage=Some((d.number,p.number));}ui.label(format!("{}  ·  offset {}",gib(p.length),gib(p.start)));});});}
                }
            });}
            if s.disks.is_empty(){ui.label("No physical disks were discovered.");}
            ui.heading("Mounted volumes");
            for v in s.volumes.iter().filter(|v|!v.mounts.is_empty()){if volume_row(ui,v){request=v.mounts.first().cloned();}}
            let hidden=s.volumes.iter().filter(|v|v.mounts.is_empty()).count();
            if hidden>0{ui.collapsing(format!("Unmounted / hidden volumes ({hidden})"),|ui|{
                for v in s.volumes.iter().filter(|v|v.mounts.is_empty()){volume_row(ui,v);}
            });}
        });
        if let Some((d,p))=manage{self.plan_disk=d.to_string();self.plan_part=p.to_string();self.tab=Tab::Planner;self.query_plan(ctx.clone());}
        if let Some(path)=request{self.scan_path=path;self.tab=Tab::Space;self.start_scan(ctx.clone());}
    }
    fn space(&mut self,ui:&mut egui::Ui,ctx:&egui::Context){
        ui.heading("Space analyser");ui.horizontal(|ui|{
            ui.add(egui::TextEdit::singleline(&mut self.scan_path).hint_text("C:\\ or a folder").desired_width((ui.available_width()-110.0).max(140.0)));
            if self.scan_rx.is_some(){if ui.button("Cancel").clicked(){self.cancel.store(true,Ordering::Relaxed);}}
            else if ui.add_enabled(self.bench_rx.is_none(),egui::Button::new("Scan")).clicked(){self.start_scan(ctx.clone());}
        });
        ui.label(RichText::new(self.engine.label()).color(MUTED));
        if self.cached{ui.colored_label(Color32::LIGHT_YELLOW,"Saved snapshot — not verified against current disk; rescan to refresh.");}
        if !self.cache_status.is_empty(){ui.label(RichText::new(&self.cache_status).color(MUTED).small());}
        let p=&self.progress;
        ui.horizontal_wrapped(|ui|{stat(ui,"Files",p.files.load(Ordering::Relaxed).to_string());stat(ui,"Logical bytes",gib(p.bytes.load(Ordering::Relaxed)));stat(ui,"Errors",p.denied.load(Ordering::Relaxed).to_string());stat(ui,"Reparse skips",p.skipped.load(Ordering::Relaxed).to_string());});
        if self.scan_rx.is_some(){ui.spinner();ui.label("Scanning directories in the background…");}
        let Some(i)=self.scan_result.clone()else{return;};
        if let Some(e)=&i.error{ui.colored_label(Color32::LIGHT_RED,e);return;}
        let Some(root)=i.items.first()else{return;};
        ui.horizontal_wrapped(|ui|{
            ui.label(format!("{} ms  ·  {} native / {} fallback directories  ·  {} I/O workers",i.elapsed_ms,i.native_dirs,i.fallback_dirs,i.worker_count));
            if i.cancelled||i.denied>0||i.skipped>0{ui.colored_label(Color32::LIGHT_YELLOW,"Partial coverage");}
            if root.unknown_alloc>0{ui.label(format!("{} files: allocation unknown",root.unknown_alloc));}
        });
        ui.horizontal(|ui|{
            if ui.button("Root").clicked(){self.set_folder(0);}
            if self.folder!=0 && ui.button("Up").clicked(){self.set_folder(i.items[self.folder].parent);}
            ui.label(i.path(self.folder).to_string_lossy());
        });
        let n=&i.items[self.folder];ui.label(format!("{} logical  ·  {} known allocated  ·  {} files  ·  {} hardlink aliases",gib(n.logical),gib(n.allocated),n.files,n.links));
        ui.label(RichText::new("Allocation counts each known file ID once across the scan; not a reclaimable-byte estimate.").color(MUTED).small());
        let mut next=None;
        if ui.available_width()>760.0{
            ui.columns(2,|cols|{
                card(&mut cols[0],|ui|{
                    ui.heading("Space distribution");ui.label(RichText::new("Click a folder to drill down").small().color(MUTED));
                    if let Some(id)=treemap(ui,&i,&self.child_sort){if i.items[id].directory{next=Some(id);}}
                });
                card(&mut cols[1],|ui|{
                    ui.heading("Folder contents");if let Some(id)=folder_list(ui,&i,&self.child_sort){next=Some(id);}
                });
            });
        }else{
            card(ui,|ui|{ui.heading("Space distribution");if let Some(id)=treemap(ui,&i,&self.child_sort){if i.items[id].directory{next=Some(id);}}});
            if let Some(id)=folder_list(ui,&i,&self.child_sort){next=Some(id);}
        }
        if let Some(id)=next{self.set_folder(id);}
    }
    fn search_ui(&mut self,ui:&mut egui::Ui,ctx:&egui::Context){
        ui.heading("File search");if self.cached{ui.colored_label(Color32::LIGHT_YELLOW,"Saved snapshot — rescan before verifying duplicates.");}ui.label("Search filenames in your most recent index, or verify equal-size files with SHA-256.");
        ui.horizontal(|ui|{
            ui.add(egui::TextEdit::singleline(&mut self.search_term).hint_text("Name contains…").desired_width(260.0));
            ui.label("Extension");ui.add(egui::TextEdit::singleline(&mut self.extension).hint_text("zip, mp4").desired_width(90.0));
            ui.label("Min MiB");ui.add(egui::TextEdit::singleline(&mut self.min_mb).desired_width(64.0));
            if ui.add_enabled(self.search_rx.is_none()&&self.scan_result.is_some(),egui::Button::new("Search / largest")).clicked(){self.search(ctx.clone());}
        });
        ui.horizontal(|ui|{
            if self.dup_rx.is_some(){ui.spinner();if ui.button("Cancel duplicate scan").clicked(){self.dup_cancel.store(true,Ordering::Relaxed);}}
            else if ui.add_enabled(self.scan_result.is_some()&&!self.cached&&self.bench_rx.is_none()&&self.read_rx.is_none()&&self.cache_rx.is_none(),egui::Button::new("Verify duplicates")).clicked(){self.verify_duplicates(ctx.clone());}
            if self.dup_result.is_some() && ui.button("Clear duplicates").clicked(){self.dup_result=None;}
        });
        if self.search_rx.is_some(){ui.spinner();}
        let Some(i)=self.scan_result.clone() else{ui.label("Scan a drive or folder first.");return;};
        if let Some(report)=&self.dup_result{
            ui.label(format!("{} SHA-256 matched groups · {} files checked · {} skipped{}",report.groups.len(),report.checked,report.skipped,if report.cancelled{" (cancelled)"}else{""}));
            ui.label(RichText::new("No deletion is performed. Unknown file identities may include hardlinks. Results describe files at scan time.").color(MUTED));
            egui::ScrollArea::vertical().show(ui,|ui|{for group in report.groups.iter().take(500){ui.collapsing(format!("{} · {} matching files",gib(group.bytes),group.items.len()),|ui|{
                for id in &group.items{ui.label(i.path(*id).to_string_lossy());}
                ui.monospace(group.digest.iter().map(|b|format!("{b:02x}")).collect::<String>());
            });}});
            return;
        }
        ui.label(format!("{} results (up to 100,000 largest matches)",self.hits.len()));
        ui.horizontal(|ui|{ui.add(egui::TextEdit::singleline(&mut self.export_path).hint_text("Full destination .csv path").desired_width(300.0));
            if ui.add_enabled(!self.hits.is_empty()&&self.export_rx.is_none()&&self.search_rx.is_none(),egui::Button::new("Export results")).clicked(){self.export_search(ctx.clone());}});
        if !self.export_status.is_empty(){ui.label(RichText::new(&self.export_status).color(MUTED));}
        egui::ScrollArea::vertical().show_rows(ui,46.0,self.hits.len(),|ui,range|{
            for k in range{
                let id=self.hits[k];let n=&i.items[id];
                ui.horizontal(|ui|{
                    ui.vertical(|ui|{ui.set_width((ui.available_width()*0.62).max(150.0));ui.label(RichText::new(n.name.to_string_lossy()).strong());ui.label(RichText::new(i.path(id).to_string_lossy()).small().color(MUTED));});
                    ui.label(gib(n.logical));ui.label(if n.unknown_alloc>0{"Allocation unknown".into()}else{gib(n.allocated)});
                });
            }
        });
    }
    fn history_ui(&mut self,ui:&mut egui::Ui){
        ui.heading("Storage history");
        ui.label("Local snapshots from completed scans without access errors. Reparse points remain excluded.");
        if !self.history_status.is_empty(){ui.colored_label(Color32::LIGHT_YELLOW,&self.history_status);}
        let Some(last)=self.history.scans.last()else{ui.label("No completed snapshots yet.");return;};
        let series:Vec<_>=self.history.scans.iter().filter(|s|s.path==last.path).collect();
        ui.label(last.path.to_string_lossy());ui.horizontal_wrapped(|ui|{
            stat(ui,"Latest logical",gib(last.logical));stat(ui,"Files",last.files.to_string());stat(ui,"Saved scans",series.len().to_string());
        });
        let(rect,_)=ui.allocate_exact_size(Vec2::new(ui.available_width(),130.0),Sense::hover());
        ui.painter().rect_filled(rect,4.0,PANEL);
        let max=series.iter().map(|s|s.logical).max().unwrap_or(1).max(1);
        let points:Vec<_>=series.iter().enumerate().map(|(k,s)|egui::pos2(rect.left()+10.0+(rect.width()-20.0)*k as f32/(series.len().saturating_sub(1).max(1) as f32),rect.bottom()-10.0-(rect.height()-20.0)*s.logical as f32/max as f32)).collect();
        if points.len()>1{ui.painter().add(egui::Shape::line(points,egui::Stroke::new(2.0_f32,ACCENT)));}else if let Some(pt)=points.first(){ui.painter().circle_filled(*pt,4.0,ACCENT);}
        if series.len()>1{
            let prev=series[series.len()-2];let change=last.logical as i128-prev.logical as i128;
            ui.label(format!("Since previous scan: {}{}",if change<0{"−"}else{"+"},gib(change.unsigned_abs().min(u64::MAX as u128) as u64)));
        }
        ui.heading("Largest folders in latest snapshot");
        egui::ScrollArea::vertical().show(ui,|ui|{for (name,size) in last.folders.iter().take(30){ui.horizontal(|ui|{ui.label(name);ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{ui.label(gib(*size));});});}});
    }
    fn bench_ui(&mut self,ui:&mut egui::Ui,ctx:&egui::Context){
        ui.heading("Benchmarks");ui.label("Compare two read-only metadata scan engines on the same directory. Second pass may benefit from the OS cache.");
        ui.horizontal(|ui|{
            ui.add(egui::TextEdit::singleline(&mut self.bench_path).hint_text("Folder to benchmark").desired_width(360.0));
            if self.bench_rx.is_some(){if ui.button("Cancel").clicked(){self.bench_cancel.store(true,Ordering::Relaxed);}}
            else if ui.add_enabled(self.scan_rx.is_none()&&self.dup_rx.is_none()&&self.read_rx.is_none()&&self.cache_rx.is_none(),egui::Button::new("Run comparison")).clicked(){self.benchmark(ctx.clone());}
        });
        if self.bench_rx.is_some(){ui.spinner();ui.label("Benchmark running…");}
        for b in &self.bench_results{card(ui,|ui|{
            ui.heading(b.method);ui.horizontal_wrapped(|ui|{stat(ui,"Elapsed",format!("{} ms",b.ms));stat(ui,"Files",b.files.to_string());stat(ui,"Logical size",gib(b.bytes));stat(ui,"Errors",b.errors.to_string());});
        });}
        ui.label(RichText::new("Compare equal file counts, sizes and permissions. The second pass may be cached.").color(MUTED));
        ui.separator();ui.heading("Read-only file throughput");
        ui.label("Enter an existing file (ideally large) above. Tests up to 1 GiB sequential and 1,024 random 4 KiB reads. OS caching affects results.");
        if self.read_rx.is_some(){ui.spinner();if ui.button("Cancel read test").clicked(){self.bench_cancel.store(true,Ordering::Relaxed);}}
        else if ui.add_enabled(self.bench_rx.is_none()&&self.scan_rx.is_none()&&self.dup_rx.is_none(),egui::Button::new("Run file read test")).clicked(){self.read_benchmark(ctx.clone());}
        if let Some(result)=&self.read_result{match result{
            Ok(r)=>card(ui,|ui|{ui.horizontal_wrapped(|ui|{stat(ui,"Sequential",format!("{:.1} MiB/s",r.sequential_mib_s));stat(ui,"Random",format!("{:.0} IOPS",r.random_iops));stat(ui,"Avg latency",format!("{:.3} ms",r.avg_ms));stat(ui,"P95 latency",format!("{:.3} ms",r.p95_ms));});}),
            Err(e)=>{ui.colored_label(Color32::LIGHT_YELLOW,e);}
        }}
    }
    fn health_ui(&mut self,ui:&mut egui::Ui,ctx:&egui::Context){
        ui.horizontal(|ui|{
            ui.heading("Drive health");
            if ui.add_enabled(self.health_rx.is_none()&&self.snapshot.is_some(),egui::Button::new("Query drive health")).clicked(){self.refresh_health(ctx.clone());}
            if self.health_rx.is_some(){ui.spinner();}
        });
        ui.label("Reported firmware values only; unsupported readings are unknown, not healthy. No SMART settings are changed.");
        if self.health_result.is_empty(){ui.label("Query health to retrieve available telemetry.");}
        for h in &self.health_result{card(ui,|ui|{
            let name=self.snapshot.as_ref().and_then(|s|s.disks.iter().find(|d|d.number==h.number)).map(|d|d.model.as_str()).unwrap_or("Physical drive");
            ui.heading(format!("Disk {} · {}",h.number,name));
            if let Some(e)=&h.error{ui.colored_label(Color32::LIGHT_YELLOW,e);}
            ui.horizontal_wrapped(|ui|{
                stat(ui,"Temperature",h.temperature.map(|x|format!("{x} °C")).unwrap_or("Unknown".into()));
                stat(ui,"Endurance used",h.percent_used.map(|x|format!("{x}%")).unwrap_or("Unknown".into()));
                stat(ui,"Spare",h.spare.map(|x|format!("{x}%")).unwrap_or("Unknown".into()));
                stat(ui,"Power-on hours",h.power_hours.map(|x|x.to_string()).unwrap_or("Unknown".into()));
                stat(ui,"Media errors",h.media_errors.map(|x|x.to_string()).unwrap_or("Unknown".into()));
            });
            match(h.critical_warning,h.predicted_failure){
                (Some(0),_)=>{ui.label("NVMe critical warning bits: none reported");},
                (Some(w),_)=>{ui.colored_label(Color32::LIGHT_RED,format!("NVMe critical warning bits: 0x{w:02x}"));},
                (None,Some(true))=>{ui.colored_label(Color32::LIGHT_RED,"Device reports predicted failure");},
                (None,Some(false))=>{ui.label("No predicted failure reported");},
                _=>{ui.label("Failure prediction unknown");}
            }
        });}
    }
    fn settings(&mut self,ui:&mut egui::Ui,ctx:&egui::Context){
        ui.heading("Settings");
        card(ui,|ui|{
            ui.label("Scan engine");ui.radio_value(&mut self.engine,Engine::Auto,"Automatic native batches");ui.radio_value(&mut self.engine,Engine::Walker,"Portable directory walker");
            ui.separator();
            let mut save=self.save_history;
            if ui.checkbox(&mut save,"Save completed scan history locally").changed(){
                if let Some(dir)=self.history_path.as_ref().and_then(|p|p.parent()){
                    let flag=dir.join("history.disabled");
                    let result=if save{match std::fs::remove_file(&flag){Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(()),r=>r}}
                    else{std::fs::create_dir_all(dir).and_then(|_|std::fs::write(&flag,b"disabled"))};
                    match result{Ok(())=>self.save_history=save,Err(e)=>self.history_status=e.to_string()}
                }
            }
            if ui.button("Clear saved history").clicked(){
                if let Some(path)=&self.history_path{
                    match std::fs::remove_file(path){Ok(())=>self.history=history::History::default(),
                        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>self.history=history::History::default(),
                        Err(e)=>self.history_status=e.to_string()}
                }
            }
            if !self.history_status.is_empty(){ui.colored_label(Color32::LIGHT_YELLOW,&self.history_status);}
        });
        card(ui,|ui|{
            ui.heading("Local index cache");ui.label("Optional: saves filenames and directory metadata on this PC only, up to 512 MiB. Unverified snapshots are marked stale.");
            let mut enabled=self.cache_enabled;
            if ui.checkbox(&mut enabled,"Save index and restore on startup").changed(){
                if let Some(dir)=self.cache_path.as_ref().and_then(|p|p.parent()){
                    let flag=dir.join("index.enabled");
                    let r=if enabled{std::fs::create_dir_all(dir).and_then(|_|std::fs::write(&flag,b"enabled"))}
                    else{match std::fs::remove_file(&flag){Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(()),r=>r}};
                    match r{Ok(())=>{self.cache_enabled=enabled;if enabled{self.save_cache(ctx.clone());}},Err(e)=>self.cache_status=e.to_string()}
                }
            }
            ui.horizontal(|ui|{
                if ui.add_enabled(self.scan_result.is_some()&&!self.cached&&self.cache_save_rx.is_none(),egui::Button::new("Save current index")).clicked(){self.save_cache(ctx.clone());}
                if ui.add_enabled(self.cache_rx.is_none()&&self.scan_rx.is_none()&&self.dup_rx.is_none(),egui::Button::new("Restore / reconcile")).clicked(){self.load_cache(ctx.clone());}
                if ui.add_enabled(self.cache_save_rx.is_none()&&self.cache_rx.is_none(),egui::Button::new("Clear index cache")).clicked(){if let Some(p)=&self.cache_path{match std::fs::remove_file(p){Ok(())=>self.cache_status="Index cleared".into(),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>self.cache_status="No saved index".into(),Err(e)=>self.cache_status=e.to_string()}}}
            });
            ui.checkbox(&mut self.watch_enabled,"Monitor supported volume journal while open (every 30 seconds)");
            ui.label(RichText::new("The monitor marks changes stale without automatically rescanning. Whole-volume journal access only; the cache itself may generate journal changes.").small().color(MUTED));
            ui.label(&self.cache_status);
        });
        card(ui,|ui|{
            ui.heading("Updates");ui.label(concat!("DiskForge ",env!("CARGO_PKG_VERSION")));
            #[cfg(windows)] self.updates.ui(ui,ctx,self.scan_rx.is_none()&&self.bench_rx.is_none()&&self.dup_rx.is_none()&&self.health_rx.is_none()&&self.cache_rx.is_none()&&self.cache_save_rx.is_none()&&self.read_rx.is_none()&&self.map_rx.is_none()&&self.plan_rx.is_none()&&self.export_rx.is_none()&&self.watch_rx.is_none()&&self.op_rx.is_none());
            ui.hyperlink_to("GitHub repository","https://github.com/Jmole2667/DiskManager2.0");
            ui.label(RichText::new("Scan and diagnostics are read-only. Partition format/delete permanently remove data. No individual-file cleanup or telemetry.").color(MUTED));
        });
    }
}
fn card(ui:&mut egui::Ui,body:impl FnOnce(&mut egui::Ui)){
    egui::Frame::new().fill(PANEL).stroke(egui::Stroke::new(1.0_f32,BORDER)).corner_radius(egui::CornerRadius::same(8)).inner_margin(14).show(ui,body);
}
fn stat(ui:&mut egui::Ui,title:&str,value:String){ui.vertical(|ui|{ui.label(RichText::new(title).color(MUTED).small());ui.label(RichText::new(value).size(21.0).strong());});}
fn partition_bar(ui:&mut egui::Ui,disk:&Disk){
    if disk.length==0||!disk.layout_known{ui.label(RichText::new("Partition map unavailable").color(MUTED));return;}
    let(rect,_)=ui.allocate_exact_size(Vec2::new(ui.available_width().max(100.0),36.0),Sense::hover());
    ui.painter().rect_filled(rect,4.0,Color32::from_rgb(44,52,62));
    for(i,p)in disk.partitions.iter().enumerate(){
        let start=(p.start as f64/disk.length as f64).clamp(0.0,1.0);
        let end=(p.start.saturating_add(p.length)as f64/disk.length as f64).clamp(0.0,1.0);if end<=start{continue;}
        let r=egui::Rect::from_min_max(egui::pos2(rect.left()+rect.width()*start as f32,rect.top()+1.0),egui::pos2(rect.left()+rect.width()*end as f32,rect.bottom()-1.0));
        ui.painter().rect_filled(r,2.0,COLORS[i%COLORS.len()]);
        if r.width()>56.0{ui.painter().text(r.center(),egui::Align2::CENTER_CENTER,format!("#{}  {}",p.number,gib(p.length)),egui::FontId::proportional(12.0),Color32::WHITE);}
        ui.interact(r,ui.id().with((disk.number,p.number)),Sense::hover()).on_hover_text(format!("Partition {}  ·  {}",p.number,gib(p.length)));
    }
}
fn mapped_volume_bar(ui:&mut egui::Ui,disk:&Disk,volumes:&[Volume]){
    let bound=volumes.iter().flat_map(|v|v.extents.iter()).filter(|e|e.disk==disk.number).map(|e|e.start.saturating_add(e.length)).max().unwrap_or(0);
    let total=disk.length.max(bound);
    if total==0{ui.label(RichText::new("No mapped volume extents").color(MUTED));return;}
    let(rect,_)=ui.allocate_exact_size(Vec2::new(ui.available_width().max(100.0),40.0),Sense::hover());
    ui.painter().rect_filled(rect,4.0,Color32::from_rgb(44,52,62));
    for(i,v)in volumes.iter().enumerate(){for e in v.extents.iter().filter(|e|e.disk==disk.number){
        let start=(e.start as f64/total as f64).clamp(0.0,1.0);let end=(e.start.saturating_add(e.length)as f64/total as f64).clamp(0.0,1.0);
        if end<=start{continue;}
        let r=egui::Rect::from_min_max(egui::pos2(rect.left()+rect.width()*start as f32,rect.top()+1.0),egui::pos2(rect.left()+rect.width()*end as f32,rect.bottom()-1.0));
        ui.painter().rect_filled(r,2.0,COLORS[i%COLORS.len()]);
        let label=v.mounts.first().map(String::as_str).unwrap_or("Unmounted");
        if r.width()>64.0{ui.painter().with_clip_rect(r).text(r.center(),egui::Align2::CENTER_CENTER,format!("{label}  {}",gib(e.length)),egui::FontId::proportional(13.0),Color32::WHITE);}
    }}
    if disk.length==0{ui.label(RichText::new(format!("At least {} mapped; physical size unknown",gib(bound))).small().color(MUTED));}
}
fn volume_row(ui:&mut egui::Ui,v:&Volume)->bool{
    let mut chosen=false;card(ui,|ui|{
        ui.horizontal(|ui|{
            ui.label(RichText::new(if v.mounts.is_empty(){"No mount path".into()}else{v.mounts.join("  ")}).strong());ui.label(format!("{}  ·  {}",v.label,v.filesystem));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{if !v.mounts.is_empty(){chosen=ui.button("Analyse space").clicked();}});
        });
        if let(Some(total),Some(free))=(v.total,v.free){
            let used=total.saturating_sub(free);ui.add(egui::ProgressBar::new(if total>0{used as f32/total as f32}else{0.0}).fill(ACCENT));
            ui.label(format!("{} used  /  {} total  ·  {} free",gib(used),gib(total),gib(free)));
        }else{ui.label("Capacity unknown");}
        if !v.extents.is_empty(){ui.label(RichText::new(format!("Disk mapping: {}",v.extents.iter().map(|e|format!("{} ({} at {})",e.disk,gib(e.length),gib(e.start))).collect::<Vec<_>>().join(" · "))).color(MUTED).small());}
    });chosen
}
// Bounded, proportional treemap for the current directory. Split the longest
// dimension recursively into near-equal weight groups; the tail is aggregated.
fn folder_list(ui:&mut egui::Ui,i:&Index,sorted:&[usize])->Option<usize>{
    let mut next=None;
    ui.horizontal(|ui|{ui.label(RichText::new("Name").small().color(MUTED));ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{ui.label(RichText::new("Allocated / logical").small().color(MUTED));});});
    ui.separator();
    let height=ui.available_height().max(180.0).min(390.0);
    egui::ScrollArea::vertical().max_height(height).show_rows(ui,36.0,sorted.len(),|ui,range|{
        for k in range{let id=sorted[k];let n=&i.items[id];
            ui.horizontal(|ui|{
                let label=if n.directory{format!("▸ {}",n.name.to_string_lossy())}else{n.name.to_string_lossy().into_owned()};
                if ui.add_sized([ui.available_width()*0.53,28.0],egui::Button::new(label).frame(false)).on_hover_text(i.path(id).to_string_lossy()).clicked()&&n.directory{next=Some(id);}
                ui.label(gib(n.logical));ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    ui.label(RichText::new(if n.unknown_alloc>0{format!("{} known",gib(n.allocated))}else{gib(n.allocated)}).small().color(MUTED));
                });
            });
        }
    });next
}
fn treemap(ui:&mut egui::Ui,idx:&Index,children:&[usize])->Option<usize>{
    let mut tiles:Vec<(Option<usize>,u64)>=children.iter().take(30).filter_map(|&id|{let bytes=idx.items[id].logical;(bytes>0).then_some((Some(id),bytes))}).collect();
    let other=children.iter().skip(30).map(|&id|idx.items[id].logical).fold(0u64,u64::saturating_add);if other>0{tiles.push((None,other));}
    if tiles.is_empty(){return None;}
    let(rect,_)=ui.allocate_exact_size(Vec2::new(ui.available_width(),(ui.available_height()-28.0).clamp(205.0,380.0)),Sense::hover());
    let mut stack=vec![(rect,0,tiles.len())];let mut result=None;
    while let Some((r,lo,hi))=stack.pop(){
        if hi-lo==1{
            let(id,bytes)=tiles[lo];let area=r.shrink(1.0);if area.width()<=0.0||area.height()<=0.0{continue;}
            ui.painter().rect_filled(area,3.0,COLORS[lo%COLORS.len()]);
            let name=id.map(|x|idx.items[x].name.to_string_lossy().into_owned()).unwrap_or("Other items".into());
            if area.width()>74.0&&area.height()>35.0{
                let painter=ui.painter().with_clip_rect(area);
                painter.text(area.center(),egui::Align2::CENTER_CENTER,format!("{name}\n{}",gib(bytes)),egui::FontId::proportional(12.0),Color32::WHITE);
            }
            if ui.interact(area,ui.id().with(("tile",lo)),Sense::click()).on_hover_text(format!("{name}  ·  {}",gib(bytes))).clicked(){result=id;}
        }else{
            let sum=tiles[lo..hi].iter().map(|x|x.1 as f64).sum::<f64>();let mut accum=tiles[lo].1 as f64;let mut mid=lo+1;
            while mid+1<hi&&accum+tiles[mid].1 as f64<=sum/2.0{accum+=tiles[mid].1 as f64;mid+=1;}
            let fraction=(accum/sum)as f32;
            let (a,b)=if r.width()>=r.height(){let x=r.left()+r.width()*fraction;(egui::Rect::from_min_max(r.min,egui::pos2(x,r.bottom())),egui::Rect::from_min_max(egui::pos2(x,r.top()),r.max))}
            else{let y=r.top()+r.height()*fraction;(egui::Rect::from_min_max(r.min,egui::pos2(r.right(),y)),egui::Rect::from_min_max(egui::pos2(r.left(),y),r.max))};
            stack.push((b,mid,hi));stack.push((a,lo,mid));
        }
    }result
}
impl eframe::App for App{
    fn update(&mut self,ctx:&egui::Context,_frame:&mut eframe::Frame){
        self.poll(ctx);self.watch_index(ctx);
        if self.op_rx.is_some()&&ctx.input(|i|i.viewport().close_requested()){
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        #[cfg(windows)] self.updates.tick(ctx,self.inventory_rx.is_none()&&self.scan_rx.is_none()&&(self.scan_result.is_none()||self.cached||(self.cache_enabled&&self.cache_status=="Local index saved"))&&self.bench_rx.is_none()&&self.dup_rx.is_none()&&self.health_rx.is_none()&&self.cache_rx.is_none()&&self.cache_save_rx.is_none()&&self.read_rx.is_none()&&self.map_rx.is_none()&&self.plan_rx.is_none()&&self.export_rx.is_none()&&self.watch_rx.is_none()&&self.op_rx.is_none());
        if self.inventory_rx.is_some()||self.scan_rx.is_some()||self.search_rx.is_some()||self.bench_rx.is_some()||self.dup_rx.is_some()||self.health_rx.is_some()||self.cache_rx.is_some()||self.cache_save_rx.is_some()||self.read_rx.is_some()||self.map_rx.is_some()||self.plan_rx.is_some()||self.export_rx.is_some()||self.watch_rx.is_some()||self.op_rx.is_some(){ctx.request_repaint_after(Duration::from_millis(150));}
        egui::SidePanel::left("navigation").exact_width(200.0).resizable(false).frame(egui::Frame::new().fill(Color32::from_rgb(17,27,38)).stroke(egui::Stroke::new(1.0_f32,BORDER)).inner_margin(12)).show(ctx,|ui|{
            ui.add_space(8.0);ui.horizontal(|ui|{
                let(r,_)=ui.allocate_exact_size(Vec2::splat(30.0),Sense::hover());
                ui.painter().rect_filled(r,7.0,Color32::from_rgb(31,72,75));
                for n in 0..3{let y=r.top()+7.0+n as f32*7.0;ui.painter().line_segment([egui::pos2(r.left()+6.0,y),egui::pos2(r.right()-6.0,y)],egui::Stroke::new(3.0_f32,ACCENT));}
                ui.label(RichText::new("DiskForge").size(22.0).strong().color(TEXT));
            });ui.add_space(20.0);
            for(tab,label)in[(Tab::Overview,"Overview"),(Tab::Disks,"Disks & partitions"),(Tab::Space,"Space analyser"),(Tab::Search,"File search"),(Tab::History,"Storage history"),(Tab::Health,"Drive health"),(Tab::Allocation,"Allocation map"),(Tab::Planner,"Partition operations"),(Tab::Bench,"Benchmarks"),(Tab::Settings,"Settings")]{
                let(r,response)=ui.allocate_exact_size(Vec2::new(ui.available_width(),35.0),Sense::click());
                let selected=self.tab==tab;
                if selected||response.hovered(){ui.painter().rect_filled(r,5.0,if selected{Color32::from_rgb(33,70,77)}else{Color32::from_rgb(31,46,58)});}
                if selected{ui.painter().rect_filled(egui::Rect::from_min_size(r.min,Vec2::new(3.0,r.height())),2.0,ACCENT);}
                ui.painter().text(egui::pos2(r.left()+12.0,r.center().y),egui::Align2::LEFT_CENTER,label,egui::FontId::proportional(14.0),if selected{Color32::WHITE}else{TEXT});
                if response.clicked(){self.tab=tab;}
            }
            ui.separator();ui.label(RichText::new("PROTECTED OPERATIONS").small().color(ACCENT));ui.label(RichText::new(concat!("v",env!("CARGO_PKG_VERSION"))).small().color(MUTED));
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(18)).show(ctx,|ui|match self.tab{
            Tab::Overview|Tab::Disks=>self.disks(ui,ctx),Tab::Space=>self.space(ui,ctx),Tab::Search=>self.search_ui(ui,ctx),
            Tab::History=>self.history_ui(ui),
            Tab::Bench=>{egui::ScrollArea::vertical().show(ui,|ui|self.bench_ui(ui,ctx));},
            Tab::Settings=>{egui::ScrollArea::vertical().show(ui,|ui|self.settings(ui,ctx));},
            Tab::Health=>{egui::ScrollArea::vertical().show(ui,|ui|self.health_ui(ui,ctx));},
            Tab::Allocation=>{egui::ScrollArea::vertical().show(ui,|ui|self.map_ui(ui,ctx));},
            Tab::Planner=>{egui::ScrollArea::vertical().show(ui,|ui|self.planner_ui(ui,ctx));}
        });
    }
}
fn main()->eframe::Result<()>{
    let args:Vec<_>=std::env::args_os().skip(1).collect();
    let initial=if args.len()==2&&args[0]=="--scan"{Some(PathBuf::from(&args[1]))}else{None};
    let options=eframe::NativeOptions{viewport:egui::ViewportBuilder::default().with_inner_size([1100.0,740.0]).with_min_inner_size([760.0,480.0]),..Default::default()};
    eframe::run_native("DiskForge",options,Box::new(move|cc|{
        let mut app=App::new(cc);
        if let Some(path)=initial{
            app.cache_rx=None;app.scan_path=path.to_string_lossy().into_owned();app.tab=Tab::Space;
            app.start_scan(cc.egui_ctx.clone());
        }
        Ok(Box::new(app))
    }))
}
