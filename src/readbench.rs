// Read-only file-level throughput test; never creates files or writes to drives.
// OS caching affects results. Not a raw-device benchmark or a write endurance test.
use std::{fs,io::{self,Read,Seek,SeekFrom},path::Path,sync::atomic::{AtomicBool,Ordering},time::Instant};
#[derive(Debug,Clone)]
pub struct ResultSet{pub bytes:u64,pub sequential_mib_s:f64,pub random_iops:f64,pub avg_ms:f64,pub p95_ms:f64,pub random_reads:usize}
pub fn run(path:&Path,max_bytes:u64,cancel:&AtomicBool)->io::Result<ResultSet>{
    let m=fs::symlink_metadata(path)?;
    if !m.is_file()||crate::index::is_reparse(&m)||m.len()<4096{return Err(io::Error::other("Choose a regular local file of at least 4 KiB"));}
    #[cfg(windows)] let mut file={use std::os::windows::fs::OpenOptionsExt;fs::OpenOptions::new().read(true).custom_flags(0x00200000).open(path)?};
    #[cfg(not(windows))] let mut file=fs::File::open(path)?;
    let opened=file.metadata()?;
    if !opened.is_file()||crate::index::is_reparse(&opened)||opened.len()!=m.len(){return Err(io::Error::other("File changed"));}
    let bytes=m.len().min(max_bytes.clamp(4096,1024*1024*1024));
    let start=Instant::now();let mut left=bytes;let mut buf=vec![0u8;1024*1024];
    while left>0{
        if cancel.load(Ordering::Relaxed){return Err(io::Error::other("Cancelled"));}
        let want=left.min(buf.len()as u64)as usize;file.read_exact(&mut buf[..want])?;left-=want as u64;
    }
    let sequential_mib_s=bytes as f64/(1024.0*1024.0)/start.elapsed().as_secs_f64().max(1e-9);
    let mut latency=Vec::with_capacity(1024);let mut seed=0x9e3779b97f4a7c15u64;
    let blocks=m.len()/4096;let random_start=Instant::now();
    for _ in 0..1024{
        if cancel.load(Ordering::Relaxed){return Err(io::Error::other("Cancelled"));}
        seed=seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let now=Instant::now();file.seek(SeekFrom::Start((seed%blocks)*4096))?;file.read_exact(&mut buf[..4096])?;
        latency.push(now.elapsed().as_secs_f64()*1000.0);
    }
    let random_iops=latency.len()as f64/random_start.elapsed().as_secs_f64().max(1e-9);
    let avg_ms=latency.iter().sum::<f64>()/latency.len()as f64;latency.sort_by(f64::total_cmp);
    let p95_ms=latency[(latency.len()*95/100).min(latency.len()-1)];
    Ok(ResultSet{bytes,sequential_mib_s,random_iops,avg_ms,p95_ms,random_reads:latency.len()})
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn read_existing_file_without_writes(){
        let dir=tempfile::tempdir().unwrap();let p=dir.path().join("fixture.bin");let data=vec![1u8;16384];
        fs::write(&p,&data).unwrap();let r=run(&p,8192,&AtomicBool::new(false)).unwrap();assert_eq!(r.bytes,8192);assert_eq!(r.random_reads,1024);assert_eq!(fs::read(p).unwrap(),data);
    }
}
