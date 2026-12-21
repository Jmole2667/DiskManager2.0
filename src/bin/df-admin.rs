// This narrow binary is installed only after the disposable VHD integration gate passes. It never executes arbitrary scripts.
#[cfg(windows)]
fn main(){
    use moledisk::{operations::{Request,Operation},planner};
    use std::path::Path;
    fn msg(title:&str,body:&str,flags:u32)->i32{
        #[link(name="user32")]extern "system"{fn MessageBoxW(hwnd:*mut std::ffi::c_void,text:*const u16,caption:*const u16,kind:u32)->i32;}
        let w=|s:&str|s.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        unsafe{MessageBoxW(std::ptr::null_mut(),w(body).as_ptr(),w(title).as_ptr(),flags)}
    }
    let a:Vec<_>=std::env::args().collect();
    let ci=a.get(1).is_some_and(|s|s=="--ci-vhd"||s=="--ci-request");
    let result=(||->std::io::Result<()>{
        if ci{
            if !std::env::var("GITHUB_ACTIONS").is_ok_and(|x|x=="true"){return Err(std::io::Error::other("CI fixture only"));}
            if a[1]=="--ci-request"{
                if a.len()!=4{return Err(std::io::Error::other("CI request format"));}
                return moledisk::operations::apply(&Request::decode(&a[3])?,Some(Path::new(&a[2])));
            }
            if a.len()!=7{return Err(std::io::Error::other("CI fixture format"));}
            let disk=a[3].parse::<u32>().map_err(std::io::Error::other)?;let part=a[4].parse::<u32>().map_err(std::io::Error::other)?;
            let operation=match a[5].as_str(){
                "resize"=>Operation::Resize(a[6].parse::<u64>().map_err(std::io::Error::other)?),
                "label"=>Operation::Label(a[6].clone()),
                "letter"=>Operation::Letter(a[6].chars().next().filter(|_|a[6].len()==1).ok_or_else(||std::io::Error::other("One letter required"))?),
                _=>return Err(std::io::Error::other("Unsupported operation"))
            };
            let r=Request{target:planner::query(disk,part)?,operation};
            moledisk::operations::apply(&r,Some(Path::new(&a[2])))
        }else{
            if a.len()!=3||a[1]!="--request"{return Err(std::io::Error::other("Launch an explicit request from DiskForge"));}
            let requested=Request::decode(&a[2])?;
            let t=&requested.target;
            let current=planner::query(t.disk_number,t.partition_number)?;
            if current.disk_id!=t.disk_id||current.partition_id!=t.partition_id||current.offset!=t.offset||current.size!=t.size||current.disk_size!=t.disk_size{
                return Err(std::io::Error::other("Partition changed since preview. Query it again."));
            }
            let r=Request{target:current,operation:requested.operation};r.validate()?;
            // MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 (No).
            if msg("Confirm DiskForge partition change",&r.confirmation(),0x124)!=6{return Err(std::io::Error::other("Cancelled"));}
            moledisk::operations::apply(&r,None)
        }
    })();
    match result{Ok(())=>{if !ci{msg("DiskForge","Windows verified the requested change. Refresh the storage overview.",0x40);}},Err(e)=>{
        if ci{eprintln!("{e}");}else{msg("DiskForge operation did not complete",&e.to_string(),0x10);}
        std::process::exit(1);
    }}
}
#[cfg(not(windows))]
fn main(){eprintln!("Windows only");std::process::exit(1);}
