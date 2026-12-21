// Optional local-only index snapshots. Cache bytes are untrusted, bounded,
// versioned and structurally validated before use. A saved snapshot is stale
// until a supported journal proves it still reflects the volume.
use bincode::Options;
use crate::index::{Index,Engine};
use std::{collections::{HashMap,HashSet},fs,io,path::{Component,Path},sync::atomic::{AtomicBool,Ordering}};
const LIMIT:u64=512*1024*1024;
const MAGIC:&[u8;8]=b"DFIDX004";
fn codec()->impl Options{bincode::DefaultOptions::new().with_fixint_encoding().with_limit(LIMIT).reject_trailing_bytes()}
fn bad()->io::Error{io::Error::new(io::ErrorKind::InvalidData,"Invalid/unusable cached index")}
fn validate(i:&Index)->io::Result<()>{
    if !i.root.is_absolute()||i.items.is_empty()||!i.items[0].directory||i.items[0].parent!=0{return Err(bad());}
    let n=i.items.len();let mut assigned=vec![false;n];assigned[0]=true;
    for (id,v)in i.items.iter().enumerate(){
        if id!=0{
            let mut c=Path::new(&v.name).components();
            if v.parent>=id||!i.items[v.parent].directory||!matches!(c.next(),Some(Component::Normal(_)))||c.next().is_some()||v.name=="."||v.name==".."{return Err(bad());}
        }
        if v.first>v.end||v.end>n||(!v.directory&&v.first!=v.end){return Err(bad());}
        if v.first!=v.end&&v.first<=id{return Err(bad());}
        for k in v.first..v.end{if assigned[k]||i.items[k].parent!=id{return Err(bad());}assigned[k]=true;}
    }
    if assigned.iter().any(|x|!*x){return Err(bad());}Ok(())
}
pub fn save(path:&Path,index:&Index)->io::Result<()>{
    use std::io::Write;
    validate(index)?;
    if index.cancelled||index.error.is_some(){return Err(io::Error::other("Do not save an unfinished or failed scan"));}
    let parent=path.parent().ok_or_else(bad)?;fs::create_dir_all(parent)?;
    let mut temp=tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(MAGIC)?;
    codec().serialize_into(&mut temp,index).map_err(io::Error::other)?;
    if temp.as_file().metadata()?.len()>LIMIT{return Err(io::Error::other("Index exceeds 512 MiB cache limit"));}
    temp.as_file().sync_all()?;temp.persist(path).map_err(|e|e.error)?;Ok(())
}
pub fn load(path:&Path)->io::Result<Index>{
    use std::io::Read;
    let mut f=fs::File::open(path)?;
    if f.metadata()?.len()>LIMIT{return Err(bad());}
    let mut magic=[0u8;8];f.read_exact(&mut magic)?;if &magic!=MAGIC{return Err(bad());}
    let i:Index=codec().deserialize_from(f).map_err(io::Error::other)?;validate(&i)?;Ok(i)
}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Replay{Unchanged,Updated(usize),FullScanRequired}
// Update a small set of unaliased files, propagating size deltas through their
// ancestors. Any identity, namespace, directory or allocation uncertainty
// forces a full scan rather than risking stale or double-counted totals.
fn revise(i:&mut Index,id:usize,logical:u64,allocated:u64)->io::Result<()>{
    let old=&i.items[id];if old.directory||old.unknown_alloc!=0||old.links!=0{return Err(bad());}
    let l=logical as i128-old.logical as i128;let a=allocated as i128-old.allocated as i128;
    let mut node=id;
    loop{
        let v=&mut i.items[node];
        v.logical=u64::try_from(v.logical as i128+l).map_err(|_|bad())?;
        v.allocated=u64::try_from(v.allocated as i128+a).map_err(|_|bad())?;
        if node==0{break;}node=v.parent;
    }Ok(())
}
#[cfg(windows)]
pub fn replay(i:&mut Index,cancel:&AtomicBool)->io::Result<Replay>{
    let Some(old)=i.journal else{return Ok(Replay::FullScanRequired);};
    let Some(letter)=crate::native::root_letter(&i.root)else{return Ok(Replay::FullScanRequired);};
    let Ok((volume,live))=crate::native::root_journal(&i.root)else{return Ok(Replay::FullScanRequired);};
    if Some(&volume)!=i.volume_id.as_ref()||!old.can_resume(live){return Ok(Replay::FullScanRequired);}
    if old.next==live.next{return Ok(Replay::Unchanged);}
    let Ok(changes)=crate::native::journal_changes(&letter,old,cancel)else{return Ok(Replay::FullScanRequired);};
    if changes.len()>50_000||cancel.load(Ordering::Relaxed){return Ok(Replay::FullScanRequired);}
    let mut changed=HashSet::new();
    for c in changes{
        // Only ordinary unnamed-data modifications and close events.
        if c.reason&!(1|2|4|0x80000000)!=0 || c.attributes&0x10!=0{return Ok(Replay::FullScanRequired);}
        changed.insert(c.file);
    }
    let mut targets:HashMap<[u8;16],usize>=HashMap::new();
    for (id,n) in i.items.iter().enumerate(){
        if let Some(fid)=n.id{if changed.contains(&fid){
            if n.directory||n.unknown_alloc!=0||n.links!=0||targets.insert(fid,id).is_some(){return Ok(Replay::FullScanRequired);}
        }}
    }
    if targets.len()!=changed.len(){return Ok(Replay::FullScanRequired);}
    let mut folders:HashMap<usize,Vec<usize>>=HashMap::new();
    for id in targets.values(){folders.entry(i.items[*id].parent).or_default().push(*id);}
    let mut deltas=Vec::new();
    for(parent,ids)in folders{
        if cancel.load(Ordering::Relaxed){return Ok(Replay::FullScanRequired);}
        let Ok((entries,errors,native))=crate::index::directory(&i.path(parent),Engine::Auto,cancel)else{return Ok(Replay::FullScanRequired);};
        if errors!=0||!native{return Ok(Replay::FullScanRequired);}
        let names:HashMap<_,_>=entries.iter().filter(|e|!e.reparse).map(|e|(&e.name,e)).collect();
        if names.len()!=i.children(parent).len(){return Ok(Replay::FullScanRequired);}
        for child in i.children(parent){
            let old=&i.items[child];let Some(new)=names.get(&old.name)else{return Ok(Replay::FullScanRequired);};
            if old.id!=new.id||old.directory!=new.directory{return Ok(Replay::FullScanRequired);}
        }
        for id in ids{
            let n=&i.items[id];let e=names[&n.name];let Some(allocated)=e.allocated else{return Ok(Replay::FullScanRequired);};
            if e.directory{return Ok(Replay::FullScanRequired);}
            deltas.push((id,e.logical,allocated));
        }
    }
    // Requery after metadata reads: never advance checkpoint after concurrent
    // mutations; caller falls back to full scan. No disk writes take place.
    let Ok((v,after))=crate::native::root_journal(&i.root)else{return Ok(Replay::FullScanRequired);};
    if v!=volume||after.id!=live.id||after.next!=live.next{return Ok(Replay::FullScanRequired);}
    let count=deltas.len();
    for (id,l,a)in deltas{revise(i,id,l,a)?;}
    i.journal=Some(after);Ok(Replay::Updated(count))
}
#[cfg(not(windows))]
pub fn replay(_: &mut Index,_:&AtomicBool)->io::Result<Replay>{Ok(Replay::FullScanRequired)}
#[cfg(test)]
mod tests{
    use super::*;use crate::index::Item;
    #[test]fn delta_and_invalid_cache(){
        let root=std::env::temp_dir();
        let mut i=Index{root,items:vec![Item{directory:true,first:1,end:2,logical:5,allocated:8,..Default::default()},Item{name:"a".into(),logical:5,allocated:8,..Default::default()}],..Default::default()};
        validate(&i).unwrap();revise(&mut i,1,9,12).unwrap();assert_eq!(i.items[0].logical,9);assert_eq!(i.items[0].allocated,12);
        let d=tempfile::tempdir().unwrap();let path=d.path().join("index.bin");
        save(&path,&i).unwrap();assert_eq!(load(&path).unwrap().items[1].logical,9);
        i.items[1].name="../bad".into();assert!(validate(&i).is_err());
    }
}
