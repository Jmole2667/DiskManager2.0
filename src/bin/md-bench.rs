use moledisk::scan::{scan,Progress};
use std::{sync::{Arc,atomic::{AtomicBool,Ordering}},path::PathBuf};
fn main(){
    let args:Vec<_>=std::env::args_os().skip(1).collect();
    if args.first().and_then(|a|a.to_str())==Some("inventory"){
        #[cfg(windows)] {
            let i=moledisk::native::inventory();
            println!("operation,elapsed_ms,physical_disks,volumes");
            println!("inventory,{},{},{}",i.elapsed_ms,i.disks.len(),i.volumes.len());
            for w in i.warnings{eprintln!("{w}");}
            for d in i.disks{if let Some(e)=d.error{eprintln!("Disk {}: {}",d.number,e);}}
        }
        #[cfg(not(windows))] eprintln!("Inventory requires Windows.");
    }else if args.first().and_then(|a|a.to_str())==Some("scan")&&args.len()==2{
        let p=Arc::new(Progress::default());
        let r=scan(&PathBuf::from(&args[1]),p.clone(),Arc::new(AtomicBool::new(false)));
        if let Some(error)=r.root_error{eprintln!("{error}");std::process::exit(1);}
        println!("operation,elapsed_ms,files,logical_bytes,errors,skipped");
        println!("scan,{},{},{},{},{}",r.elapsed_ms,p.files.load(Ordering::Relaxed),p.bytes.load(Ordering::Relaxed),p.denied.load(Ordering::Relaxed),p.skipped.load(Ordering::Relaxed));
    }else{eprintln!("Usage: md-bench inventory | md-bench scan <directory>");std::process::exit(2);}
}
