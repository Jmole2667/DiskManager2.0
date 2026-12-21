// Explicit file report, no overwrite. Spreadsheet formula prevention applies
// to user-controlled paths (even when opening CSV directly in Excel).
use crate::index::Index;
use std::{io::{self,Write,BufWriter},path::Path};
fn csv_text(s:&str)->String{
    let s=if s.trim_start_matches([' ','\r','\n','\t']).starts_with(['=','+','-','@'])||s.starts_with(['\t','\r','\n']){format!("'{s}")}else{s.to_owned()};
    format!("\"{}\"",s.replace('"',"\"\""))
}
pub fn save(index:&Index,rows:&[usize],path:&Path,stale:bool)->io::Result<()>{
    if index.items.is_empty()||rows.iter().any(|id|*id>=index.items.len()){return Err(io::Error::other("Invalid index or selected row"));}
    if path.extension().and_then(|s|s.to_str()).is_none_or(|s|!s.eq_ignore_ascii_case("csv")){
        return Err(io::Error::other("Choose a .csv filename"));
    }
    // Write to a same-directory temp file and publish atomically without
    // replacing an existing file.
    let parent=path.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut temp=tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut out=BufWriter::new(&mut temp);
        writeln!(out,"path,type,logical_bytes,known_allocated_bytes,unknown_allocations,hardlink_aliases,stale,partial_coverage")?;
        let partial=index.cancelled||index.error.is_some()||index.denied>0||index.skipped>0;
        for &id in rows{
            let n=&index.items[id];
            writeln!(out,"{},{},{},{},{},{},{},{}",csv_text(&index.path(id).to_string_lossy()),if n.directory{"directory"}else{"file"},n.logical,n.allocated,n.unknown_alloc,n.links,stale,partial)?;
        }
        out.flush()?;
    }
    temp.as_file().sync_all()?;temp.persist_noclobber(path).map_err(|e|e.error)?;Ok(())
}
#[cfg(test)]
mod tests{
    use super::*;use std::fs;
    use crate::index::Item;
    #[test]fn export_never_overwrites(){
        let d=tempfile::tempdir().unwrap();let file=d.path().join("out.csv");
        let i=Index{root:d.path().to_owned(),items:vec![Item{directory:true,..Default::default()}],..Default::default()};
        save(&i,&[0],&file,false).unwrap();
        let old=fs::read(&file).unwrap();assert!(save(&i,&[0],&file,true).is_err());assert_eq!(old,fs::read(file).unwrap());
        assert_eq!(csv_text("=1+1"),"\"'=1+1\"");assert_eq!(csv_text("a\"b"),"\"a\"\"b\"");
    }
}
