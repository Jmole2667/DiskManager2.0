use serde::{Deserialize,Serialize};
use std::{fs,io,path::{Path,PathBuf},time::{SystemTime,UNIX_EPOCH}};
use crate::index::Index;
#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct Snapshot {pub unix:u64,pub path:PathBuf,pub logical:u64,pub allocated:Option<u64>,pub files:u64,pub folders:Vec<(String,u64)>}
#[derive(Default,Debug,Serialize,Deserialize)]
pub struct History {pub scans:Vec<Snapshot>}
impl History {
    pub fn load(path:&Path)->io::Result<Self>{
        if !path.exists(){return Ok(Self::default());}
        let file=fs::File::open(path)?;
        if file.metadata()?.len()>8*1024*1024{return Err(io::Error::new(io::ErrorKind::InvalidData,"History file too large"));}
        serde_json::from_reader(file).map_err(io::Error::other)
    }
    pub fn record(&mut self,index:&Index){
        if index.cancelled||index.error.is_some()||index.denied>0{return;}
        let Some(r)=index.items.first() else{return;};
        let mut folders=index.children(0).filter_map(|i|{let n=&index.items[i];n.directory.then(||(n.name.to_string_lossy().into_owned(),n.logical))}).collect::<Vec<_>>();
        folders.sort_unstable_by(|a,b|b.1.cmp(&a.1));folders.truncate(100);
        self.scans.push(Snapshot{unix:SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),path:index.root.clone(),logical:r.logical,allocated:(r.unknown_alloc==0).then_some(r.allocated),files:r.files,folders});
        if self.scans.len()>100{self.scans.drain(..self.scans.len()-100);}
    }
    pub fn save(&self,path:&Path)->io::Result<()>{
        let parent=path.parent().ok_or_else(||io::Error::other("Missing history directory"))?;
        fs::create_dir_all(parent)?;
        let mut temp=tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut temp,self).map_err(io::Error::other)?;
        temp.as_file().sync_all()?;
        temp.persist(path).map_err(|e|e.error)?;
        Ok(())
    }
}
pub fn data_dir()->Option<PathBuf>{
    #[cfg(windows)] {std::env::var_os("LOCALAPPDATA").map(|p|PathBuf::from(p).join("DiskForgeData"))}
    #[cfg(not(windows))] {std::env::var_os("XDG_DATA_HOME").map(|p|PathBuf::from(p).join("diskforge"))}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn save_replace_roundtrip(){
        let d=tempfile::tempdir().unwrap();let path=d.path().join("history.json");
        let mut h=History::default();h.save(&path).unwrap();
        h.scans.push(Snapshot{unix:1,path:PathBuf::from("test"),logical:42,allocated:None,files:1,folders:vec![]});
        h.save(&path).unwrap();assert_eq!(History::load(&path).unwrap().scans[0].logical,42);
    }
}
