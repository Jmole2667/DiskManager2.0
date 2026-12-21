// Compact, read-only directory index. Parent indices precede their children, so
// directory totals are computed in one reverse pass. Full paths are reconstructed
// only for selected rows, not stored for every file.
use rayon::prelude::*;
use std::{collections::{HashSet,VecDeque},ffi::OsString,fs,io,path::{Path,PathBuf},sync::{Arc,atomic::{AtomicBool,Ordering}},time::Instant};
use crate::scan::Progress;
use serde::{Serialize,Deserialize};

#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
pub enum Engine { #[default] Auto, Walker }
impl Engine { pub fn label(self)->&'static str {match self{Self::Auto=>"Native batches (automatic fallback)",Self::Walker=>"Portable directory walker"}} }
#[derive(Debug,Clone)]
pub(crate) struct Entry {
    pub name:OsString,pub directory:bool,pub logical:u64,pub allocated:Option<u64>,
    pub id:Option<[u8;16]>,pub reparse:bool,
}
#[derive(Debug,Clone,Default,Serialize,Deserialize)]
pub struct Item {
    pub name:OsString,pub parent:usize,pub directory:bool,
    pub logical:u64,pub allocated:u64,pub unknown_alloc:u64,pub files:u64,
    pub folders:u64,pub links:u64,pub first:usize,pub end:usize,
    pub id:Option<[u8;16]>,
}
#[derive(Debug,Default,Serialize,Deserialize)]
pub struct Index {
    pub root:PathBuf,pub items:Vec<Item>,pub elapsed_ms:u128,pub cancelled:bool,
    pub error:Option<String>,pub denied:u64,pub skipped:u64,
    pub native_dirs:u64,pub fallback_dirs:u64,pub worker_count:usize,
    pub journal:Option<crate::journal::Checkpoint>,pub volume_id:Option<String>,
}
impl Index {
    pub fn path(&self,mut id:usize)->PathBuf{
        let mut names=Vec::new();
        while id!=0 && id<self.items.len() {
            let n=&self.items[id];names.push(&n.name);
            if n.parent>=id{break;}id=n.parent;
        }
        let mut path=self.root.clone();
        for name in names.into_iter().rev(){path.push(name);}
        path
    }
    pub fn children(&self,id:usize)->std::ops::Range<usize>{
        self.items.get(id).map(|n|n.first..n.end).unwrap_or(0..0)
    }
    pub fn search(&self,term:&str,minimum:u64,max:usize)->Vec<usize>{
        self.search_filtered(term,"",minimum,max)
    }
    pub fn search_filtered(&self,term:&str,extension:&str,minimum:u64,max:usize)->Vec<usize>{
        let term=term.to_lowercase();
        let extensions:Vec<_>=extension.split([',',';',' ']).map(|x|x.trim().trim_start_matches('.').to_lowercase()).filter(|x|!x.is_empty()).collect();
        // Parallel filter, then bounded partial sort for largest matches.
        let mut found:Vec<_>=self.items.par_iter().enumerate().filter_map(|(i,n)|{
            (!n.directory && n.logical>=minimum &&
                (term.is_empty()||n.name.to_string_lossy().to_lowercase().contains(&term))&&
                (extensions.is_empty()||Path::new(&n.name).extension().is_some_and(|e|extensions.contains(&e.to_string_lossy().to_lowercase())))).then_some(i)
        }).collect();
        let order=|a:&usize,b:&usize|self.items[*b].logical.cmp(&self.items[*a].logical).then(a.cmp(b));
        if found.len()>max && max>0 {found.select_nth_unstable_by(max,order);found.truncate(max);}
        if max==0 {found.clear();}
        found.sort_unstable_by(order);found
    }
}
pub(crate) fn is_reparse(m:&fs::Metadata)->bool{
    #[cfg(windows)] {use std::os::windows::fs::MetadataExt; m.file_attributes() & 0x400 != 0}
    #[cfg(not(windows))] {m.file_type().is_symlink()}
}
fn portable(path:&Path,cancel:&AtomicBool)->io::Result<(Vec<Entry>,u64)>{
    let m=fs::symlink_metadata(path)?;
    if !m.is_dir()||is_reparse(&m){return Err(io::Error::new(io::ErrorKind::InvalidInput,"Not a real directory"));}
    let mut out=Vec::new();let mut errors=0;
    for e in fs::read_dir(path)? {
        if cancel.load(Ordering::Relaxed){break;}
        let e=match e {Ok(e)=>e,Err(_)=>{errors+=1;continue;}};
        let m=match e.metadata(){Ok(m)=>m,Err(_)=>{errors+=1;continue;}};
        out.push(Entry{name:e.file_name(),directory:m.is_dir(),logical:if m.is_file(){m.len()}else{0},allocated:None,id:None,reparse:is_reparse(&m)});
    }
    Ok((out,errors))
}
pub(crate) fn directory(path:&Path,engine:Engine,cancel:&AtomicBool)->io::Result<(Vec<Entry>,u64,bool)>{
    #[cfg(windows)] if engine==Engine::Auto {
        match crate::bulk::enumerate(path,cancel) {
            Ok(v)=>return Ok((v,0,true)),
            Err(e) if matches!(e.raw_os_error(),Some(1|50|87|124))=>{}, // unsupported provider / FS
            Err(e)=>return Err(e),
        }
    }
    let _=engine;
    portable(path,cancel).map(|(v,e)|(v,e,false))
}
pub fn build(root:&Path,engine:Engine,p:Arc<Progress>,cancel:Arc<AtomicBool>)->Index {
    let now=Instant::now();
    let mut idx=Index {root:root.to_path_buf(),..Default::default()};
    let meta=match fs::symlink_metadata(root){Ok(m)=>m,Err(e)=>{idx.error=Some(e.to_string());return idx;}};
    if !meta.is_dir()||is_reparse(&meta){idx.error=Some("Choose a real directory, not a reparse point".into());return idx;}
    let root=match root.canonicalize(){Ok(r)=>r,Err(e)=>{idx.error=Some(e.to_string());return idx;}};
    idx.root=root.clone();
    #[cfg(windows)] let start_journal=crate::native::root_journal(&root).ok();
    #[cfg(not(windows))] let start_journal:Option<(String,crate::journal::Checkpoint)>=None;
    // Keep the I/O worker pool independent of search and UI threads. Avoid
    // unbounded random seeks on rotating media.
    #[cfg(windows)] let seek={
        // Media identification occasionally blocks in the storage driver.
        // Do not delay first scan work by hundreds of milliseconds.
        static PROBE:AtomicBool=AtomicBool::new(false);
        if PROBE.compare_exchange(false,true,Ordering::AcqRel,Ordering::Relaxed).is_ok(){
            let path=root.clone();let(tx,rx)=std::sync::mpsc::channel();
            std::thread::spawn(move||{let r=crate::native::root_seek_penalty(&path);PROBE.store(false,Ordering::Release);let _=tx.send(r);});
            rx.recv_timeout(std::time::Duration::from_millis(12)).ok().flatten()
        }else{None}
    };
    #[cfg(not(windows))] let seek:Option<bool>=None;
    let cores=std::thread::available_parallelism().map(|x|x.get()).unwrap_or(2);
    let worker_count=match seek{Some(true)=>cores.min(2),Some(false)=>cores.min(12),None=>cores.min(4)}.max(1);
    let pool=rayon::ThreadPoolBuilder::new().num_threads(worker_count).build();
    idx.worker_count=worker_count;
    idx.items.push(Item{name:root.as_os_str().to_owned(),directory:true,..Default::default()});
    let mut seen=HashSet::<[u8;16]>::new();
    let mut queue=VecDeque::from([(0usize,root)]);
    let mut batch=Vec::with_capacity(64);
    while !queue.is_empty() && !cancel.load(Ordering::Relaxed) {
        batch.clear();
        for _ in 0..64 {if let Some(task)=queue.pop_front(){batch.push(task);}else{break;}}
        let results:Vec<_>=match &pool{
            Ok(pool)=>pool.install(||batch.par_iter().map(|(_,path)|directory(path,engine,&cancel)).collect()),
            Err(_)=>batch.iter().map(|(_,path)|directory(path,engine,&cancel)).collect(),
        };
        for ((parent,path),result) in batch.drain(..).zip(results) {
            if cancel.load(Ordering::Relaxed){break;}
            let (entries,errors,native)=match result {
                Ok(r)=>r,
                Err(e)=>{idx.denied+=1;p.denied.fetch_add(1,Ordering::Relaxed);
                    if parent==0{idx.error=Some(e.to_string());}
                    continue;}
            };
            idx.denied+=errors;p.denied.fetch_add(errors,Ordering::Relaxed);
            if native{idx.native_dirs+=1;}else{idx.fallback_dirs+=1;}
            let first=idx.items.len();let(mut files,mut bytes,mut skipped)=(0u64,0u64,0u64);
            for e in entries {
                if cancel.load(Ordering::Relaxed){break;}
                if e.reparse {skipped+=1;continue;}
                let mut item=Item{name:e.name,parent,directory:e.directory,id:e.id,..Default::default()};
                if item.directory {
                    let id=idx.items.len();queue.push_back((id,path.join(&item.name)));item.folders=1;
                }else{
                    files+=1;bytes=bytes.saturating_add(e.logical);item.files=1;item.logical=e.logical;
                    // Allocation is a separate metric. With no reliable identity
                    // we cannot de-duplicate hardlinks; treat allocation as unknown.
                    match (e.id,e.allocated) {
                        (Some(id),Some(n)) if id!=[0;16]=>{
                            if seen.insert(id){item.allocated=n;}else{item.links=1;}
                        }
                        _=>item.unknown_alloc=1,
                    }
                }
                idx.items.push(item);
            }
            let end=idx.items.len();
            idx.items[parent].first=first;idx.items[parent].end=end;
            idx.skipped+=skipped;p.skipped.fetch_add(skipped,Ordering::Relaxed);
            p.files.fetch_add(files,Ordering::Relaxed);p.bytes.fetch_add(bytes,Ordering::Relaxed);
        }
    }
    // Child indices follow their parent, including directories discovered in
    // later batches. Each amount is attributed to one path, not each hardlink.
    for child in (1..idx.items.len()).rev(){
        let n=&idx.items[child];let parent=n.parent;
        let (logical,allocated,unknown,files,folders,links)=(n.logical,n.allocated,n.unknown_alloc,n.files,n.folders,n.links);
        let a=&mut idx.items[parent];
        a.logical=a.logical.saturating_add(logical);a.allocated=a.allocated.saturating_add(allocated);
        a.unknown_alloc+=unknown;a.files+=files;a.folders+=folders;a.links+=links;
    }
    idx.cancelled=cancel.load(Ordering::Relaxed);idx.elapsed_ms=now.elapsed().as_millis();
    // Only a complete, stable whole-volume snapshot can be replayed.
    #[cfg(windows)] if !idx.cancelled && idx.denied==0 && idx.error.is_none() && idx.fallback_dirs==0 {
        if let (Some((volume,before)),Ok((after_volume,after)))=(start_journal,crate::native::root_journal(&idx.root)){
            if volume==after_volume && before.id==after.id && before.next==after.next{
                idx.volume_id=Some(volume);idx.journal=Some(after);
            }
        }
    }
    idx
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn nested_totals_and_search(){
        let d=tempfile::tempdir().unwrap();let p=d.path();
        fs::create_dir_all(p.join("one/two")).unwrap();
        fs::write(p.join("root.txt"),b"1234").unwrap();
        fs::write(p.join("one/two/test.bin"),b"123456").unwrap();
        let i=build(p,Engine::Walker,Arc::new(Progress::default()),Arc::new(AtomicBool::new(false)));
        assert!(i.error.is_none(),"{:?}",i.error);
        assert_eq!(i.items[0].logical,10);assert_eq!(i.items[0].files,2);
        assert_eq!(i.items[0].folders,2);assert_eq!(i.items[0].unknown_alloc,2);
        let hit=i.search(".bin",0,10);assert_eq!(hit.len(),1);assert!(i.path(hit[0]).ends_with("one/two/test.bin"));assert_eq!(i.search_filtered("", ".BIN,txt",0,10).len(),2);assert_eq!(i.search_filtered("","pdf",0,10).len(),0);
    }
    #[cfg(windows)]
    #[test] fn native_batch_hardlink(){
        let d=tempfile::tempdir().unwrap();
        let a=d.path().join("a");fs::write(&a,vec![5;65536]).unwrap();
        fs::hard_link(&a,d.path().join("b")).unwrap();
        let i=build(d.path(),Engine::Auto,Arc::new(Progress::default()),Arc::new(AtomicBool::new(false)));
        assert!(i.error.is_none(),"{:?}",i.error);assert_eq!(i.items[0].logical,131072);
        if i.native_dirs>0{
            assert_eq!(i.items[0].links,1);
            assert_eq!(i.items[0].unknown_alloc,0);
            assert!(i.items[0].allocated>=65536);
            assert_eq!(i.items.iter().filter(|n|n.links==1).count(),2);
        }
    }
    #[test] fn cancel_before_scan(){
        let d=tempfile::tempdir().unwrap();
        let i=build(d.path(),Engine::Walker,Arc::new(Progress::default()),Arc::new(AtomicBool::new(true)));
        assert!(i.cancelled);assert_eq!(i.items.len(),1);
    }
}
