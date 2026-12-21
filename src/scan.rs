// A baseline, non-destructive walker. Uses logical file sizes, does not follow
// reparse points, does not open file contents. Native NTFS allocation engine is
// a separate future backend, never confused with these results.
use rayon::prelude::*;
use std::{fs,path::{Path,PathBuf},sync::{Arc,atomic::{AtomicBool,AtomicU64,Ordering}},time::Instant};
#[derive(Debug,Clone,Default)]
pub struct Node { pub path:PathBuf,pub bytes:u64,pub files:u64,pub errors:u64,pub skipped:u64 }
#[derive(Debug,Default)]
pub struct Progress { pub files:AtomicU64,pub bytes:AtomicU64,pub denied:AtomicU64,pub skipped:AtomicU64 }
#[derive(Debug,Default)]
pub struct ScanResult { pub nodes:Vec<Node>,pub elapsed_ms:u128,pub cancelled:bool,pub root_error:Option<String> }
#[cfg(windows)]
fn is_reparse(m:&fs::Metadata)->bool{use std::os::windows::fs::MetadataExt;m.file_attributes() & 0x400 != 0}
#[cfg(not(windows))]
fn is_reparse(m:&fs::Metadata)->bool{m.file_type().is_symlink()}
fn visit(root:fs::DirEntry,p:&Progress,cancel:&AtomicBool)->Node{
    let mut stats=Node{path:root.path(),..Default::default()};
    let mut pending=Some(root);
    let mut stack:Vec<fs::ReadDir>=Vec::new();
    let mut batched_files=0u64;let mut batched_bytes=0u64;
    loop{
        if cancel.load(Ordering::Relaxed){break;}
        let e=if let Some(e)=pending.take(){e}else{
            match stack.last_mut(){
                Some(dir)=>match dir.next(){
                    Some(Ok(e))=>e,
                    Some(Err(_))=>{stats.errors+=1;p.denied.fetch_add(1,Ordering::Relaxed);continue;},
                    None=>{stack.pop();continue;}
                },
                None=>break,
            }
        };
        // On Windows read_dir already returned most metadata; avoid reopening each file.
        let m=match e.metadata(){Ok(m)=>m,Err(_)=>{stats.errors+=1;p.denied.fetch_add(1,Ordering::Relaxed);continue;}};
        if is_reparse(&m){stats.skipped+=1;p.skipped.fetch_add(1,Ordering::Relaxed);continue;}
        if m.is_dir(){
            match fs::read_dir(e.path()){
                Ok(entries)=>stack.push(entries),
                Err(_)=>{stats.errors+=1;p.denied.fetch_add(1,Ordering::Relaxed);}
            }
        }else if m.is_file(){
            let bytes=m.len();stats.bytes=stats.bytes.saturating_add(bytes);stats.files+=1;
            batched_bytes=batched_bytes.saturating_add(bytes);batched_files+=1;
            if batched_files>=256{
                p.bytes.fetch_add(batched_bytes,Ordering::Relaxed);p.files.fetch_add(batched_files,Ordering::Relaxed);
                batched_bytes=0;batched_files=0;
            }
        }
    }
    p.bytes.fetch_add(batched_bytes,Ordering::Relaxed);p.files.fetch_add(batched_files,Ordering::Relaxed);
    stats
}
pub fn scan(path:&Path,p:Arc<Progress>,cancel:Arc<AtomicBool>)->ScanResult{
    let t=Instant::now();
    let metadata=match fs::symlink_metadata(path){Ok(m)=>m,Err(e)=>return ScanResult{root_error:Some(e.to_string()),..Default::default()}};
    if !metadata.is_dir() || is_reparse(&metadata){return ScanResult{root_error:Some("Choose a real directory, not a reparse point.".into()),..Default::default()};}
    let entries=match fs::read_dir(path){Ok(v)=>v,Err(e)=>return ScanResult{root_error:Some(e.to_string()),..Default::default()}};
    // Work is parallel across root children, bounded by Rayon worker count.
    // Inner traversal streams directory entries with an explicit iterator stack.
    let mut nodes:Vec<Node>=entries.par_bridge().filter_map(|e|match e{
        Ok(e)=>if cancel.load(Ordering::Relaxed){None}else{Some(visit(e,&p,&cancel))},
        Err(_)=>{p.denied.fetch_add(1,Ordering::Relaxed);None}
    }).collect();
    nodes.sort_unstable_by(|a,b|b.bytes.cmp(&a.bytes).then_with(||a.path.cmp(&b.path)));
    ScanResult{nodes,elapsed_ms:t.elapsed().as_millis(),cancelled:cancel.load(Ordering::Relaxed),root_error:None}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn scan_sizes(){
        let path=std::env::temp_dir().join(format!("moledisk-test-{}",std::process::id()));
        fs::create_dir_all(&path).unwrap();fs::write(path.join("a"),b"12345").unwrap();fs::create_dir_all(path.join("sub")).unwrap();fs::write(path.join("sub").join("b"),b"abc").unwrap();
        let p=Arc::new(Progress::default());let r=scan(&path,p.clone(),Arc::new(AtomicBool::new(false)));
        assert_eq!(r.nodes.iter().map(|n|n.bytes).sum::<u64>(),8);assert_eq!(p.files.load(Ordering::Relaxed),2);
        fs::remove_dir_all(path).unwrap();
    }
}
