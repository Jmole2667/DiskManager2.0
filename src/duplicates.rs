// User-initiated read-only duplicate verification. File size groups limit I/O;
// matching SHA-256 is reported, never delete anything. Hardlink aliases excluded.
use std::{collections::{BTreeMap,HashMap,HashSet},fs::{self,File},io::{self,Read},path::Path,sync::atomic::{AtomicBool,Ordering}};
use sha2::{Digest,Sha256};
use crate::index::{Index,is_reparse};
#[derive(Debug,Clone)]
pub struct Group{pub bytes:u64,pub digest:[u8;32],pub items:Vec<usize>}
#[derive(Debug,Default)]
pub struct Report{pub groups:Vec<Group>,pub checked:u64,pub skipped:u64,pub cancelled:bool}
fn digest(path:&Path,expected:u64,cancel:&AtomicBool)->io::Result<[u8;32]>{
    let old=fs::symlink_metadata(path)?;
    if !old.is_file()||is_reparse(&old)||old.len()!=expected{return Err(io::Error::other("File changed or is a reparse point"));}
    #[cfg(windows)] let mut f={
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).custom_flags(0x00200000).open(path)?
    };
    #[cfg(not(windows))] let mut f=File::open(path)?;
    let before=f.metadata()?;
    if !before.is_file()||is_reparse(&before)||before.len()!=expected||before.modified().ok()!=old.modified().ok(){return Err(io::Error::other("File changed"));}
    let mut h=Sha256::new();let mut buffer=vec![0u8;256*1024];let mut read=0u64;
    while !cancel.load(Ordering::Relaxed){
        let n=f.read(&mut buffer)?;if n==0{break;}
        read+=n as u64;if read>expected{return Err(io::Error::other("File length changed"));}
        h.update(&buffer[..n]);
    }
    if cancel.load(Ordering::Relaxed){return Err(io::Error::other("Cancelled"));}
    let after=f.metadata()?;
    if read!=expected||after.len()!=expected||after.modified().ok()!=before.modified().ok(){return Err(io::Error::other("File changed during hashing"));}
    Ok(h.finalize().into())
}
pub fn verify(index:&Index,minimum:u64,cancel:&AtomicBool)->Report{
    let mut out=Report::default();
    let mut sizes=BTreeMap::<u64,Vec<usize>>::new();let mut seen=HashSet::new();
    for (i,n) in index.items.iter().enumerate(){
        if cancel.load(Ordering::Relaxed){out.cancelled=true;return out;}
        if n.directory||n.logical<minimum||n.logical==0{continue;}
        if let Some(id)=n.id{if id!=[0;16]&&!seen.insert(id){continue;}}
        sizes.entry(n.logical).or_default().push(i);
    }
    for(size,ids)in sizes.into_iter().rev().filter(|(_,v)|v.len()>1){
        if cancel.load(Ordering::Relaxed){break;}
        let mut matches=HashMap::<[u8;32],Vec<usize>>::new();
        for id in ids{
            if cancel.load(Ordering::Relaxed){break;}
            match digest(&index.path(id),size,cancel){Ok(hash)=>{out.checked+=1;matches.entry(hash).or_default().push(id);},Err(_)=>out.skipped+=1}
        }
        out.groups.extend(matches.into_iter().filter(|(_,v)|v.len()>1).map(|(digest,items)|Group{bytes:size,digest,items}));
    }
    out.cancelled=cancel.load(Ordering::Relaxed);out
}
#[cfg(test)]
mod tests{
    use super::*;use crate::{index::{build,Engine},scan::Progress};use std::sync::Arc;
    #[test]fn equal_size_not_equal_content(){
        let d=tempfile::tempdir().unwrap();for (name,bytes) in [("a",b"abc"),("b",b"abc"),("c",b"xyz")]{fs::write(d.path().join(name),bytes).unwrap();}
        let i=build(d.path(),Engine::Auto,Arc::new(Progress::default()),Arc::new(AtomicBool::new(false)));
        let r=verify(&i,1,&AtomicBool::new(false));assert_eq!(r.groups.len(),1);assert_eq!(r.groups[0].items.len(),2);assert_eq!(r.checked,3);
    }
}
