// Checked parser for FILE_ID_EXTD_DIR_INFO. See Microsoft's Win32 documentation.
// All FFI stays in this read-only backend; no file contents or disk writes.
use std::{ffi::{c_void,OsString},io,os::windows::ffi::{OsStrExt,OsStringExt},path::Path,ptr,sync::atomic::{AtomicBool,Ordering}};
use crate::index::Entry;
type Handle=*mut c_void;
#[link(name="kernel32")]
extern "system"{
    fn CreateFileW(name:*const u16,access:u32,share:u32,security:*mut c_void,creation:u32,flags:u32,template:Handle)->Handle;
    fn CloseHandle(h:Handle)->i32;
    fn GetFileInformationByHandleEx(h:Handle,class:u32,out:*mut c_void,size:u32)->i32;
}
struct Dir(Handle);
impl Drop for Dir{fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
const HEADER:usize=88;
fn bad()->io::Error{io::Error::new(io::ErrorKind::InvalidData,"Malformed directory record")}
fn read_u32(b:&[u8],o:usize)->io::Result<u32>{Ok(u32::from_le_bytes(b.get(o..o+4).ok_or_else(bad)?.try_into().map_err(|_|bad())?))}
fn read_u64(b:&[u8],o:usize)->io::Result<u64>{Ok(u64::from_le_bytes(b.get(o..o+8).ok_or_else(bad)?.try_into().map_err(|_|bad())?))}
fn parse(b:&[u8],out:&mut Vec<Entry>)->io::Result<()>{
    let mut off=0;
    loop{
        let r=b.get(off..).ok_or_else(bad)?;
        if r.len()<HEADER{return Err(bad());}
        let next=read_u32(r,0)? as usize;let len=read_u32(r,60)? as usize;
        if len==0||len%2!=0||HEADER.checked_add(len).ok_or_else(bad)?>r.len(){return Err(bad());}
        if next!=0&&(next<HEADER+len||next%8!=0||next>=r.len()){return Err(bad());}
        let attrs=read_u32(r,56)?;
        let logical=read_u64(r,40)?;let allocated=read_u64(r,48)?;
        let units:Vec<u16>=r[HEADER..HEADER+len].chunks_exact(2).map(|x|u16::from_le_bytes([x[0],x[1]])).collect();
        if units!=[46]&&units!=[46,46]{
            if units.iter().any(|&x|matches!(x,0|47|92|58)){return Err(bad());}
            if logical>i64::MAX as u64||allocated>i64::MAX as u64{return Err(bad());}
            let id:[u8;16]=r[72..88].try_into().map_err(|_|bad())?;
            out.push(Entry{name:OsString::from_wide(&units),directory:attrs&0x10!=0,logical,allocated:Some(allocated),id:Some(id),reparse:attrs&0x400!=0});
        }
        if next==0{break;}
        off=off.checked_add(next).ok_or_else(bad)?;
    }
    Ok(())
}
pub(crate) fn enumerate(path:&Path,cancel:&AtomicBool)->io::Result<Vec<Entry>>{
    let wide:Vec<_>=path.as_os_str().encode_wide().chain(Some(0)).collect();
    // FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES, all share modes, OPEN_EXISTING,
    // BACKUP_SEMANTICS | OPEN_REPARSE_POINT. Never request write access.
    let h=unsafe{CreateFileW(wide.as_ptr(),1|0x80,7,ptr::null_mut(),3,0x02000000|0x00200000,ptr::null_mut())};
    if h==(-1isize as Handle){return Err(io::Error::last_os_error());}
    let h=Dir(h);
    let mut attributes=[0u32;2];
    if unsafe{GetFileInformationByHandleEx(h.0,9,attributes.as_mut_ptr().cast(),8)}==0{return Err(io::Error::last_os_error());}
    if attributes[0]&0x400!=0 || attributes[0]&0x10==0 {return Err(io::Error::new(io::ErrorKind::InvalidInput,"Reparse or non-directory handle"));}
    // 64 KiB: SMB commonly imposes a 64 KiB enumeration limit. u64 backing
    // provides alignment for kernel output; this view is initialized.
    let mut words=vec![0u64;8192];
    let mut out=Vec::new();
    while !cancel.load(Ordering::Relaxed){
        words.fill(0);
        if unsafe{GetFileInformationByHandleEx(h.0,19,words.as_mut_ptr().cast(),65536)}==0{
            let e=io::Error::last_os_error();if e.raw_os_error()==Some(18){break;}return Err(e);
        }
        let bytes=unsafe{std::slice::from_raw_parts(words.as_ptr().cast::<u8>(),65536)};
        parse(bytes,&mut out)?;
    }
    Ok(out)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn valid_and_truncated(){
        let mut b=vec![0u8;96];b[40..48].copy_from_slice(&42u64.to_le_bytes());b[48..56].copy_from_slice(&4096u64.to_le_bytes());
        b[60..64].copy_from_slice(&2u32.to_le_bytes());b[72]=7;b[88]=b'a';
        let mut out=Vec::new();parse(&b,&mut out).unwrap();assert_eq!(out[0].logical,42);
        assert_eq!(out[0].allocated,Some(4096));assert_eq!(out[0].name,"a");
        assert!(parse(&b[..89],&mut Vec::new()).is_err());
        b[..4].copy_from_slice(&8u32.to_le_bytes());assert!(parse(&b,&mut Vec::new()).is_err());
    }
}
