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
    }else if args.first().and_then(|a|a.to_str())==Some("allocation")&&args.len()==2{
        #[cfg(windows)] match moledisk::native::allocation_map(&args[1].to_string_lossy(),&AtomicBool::new(false)){
            Ok(m)=>println!("allocation,{},{},{}",m.elapsed_ms,m.total,m.bins.iter().map(|b|b.allocated).sum::<u64>()),
            Err(e)=>{eprintln!("Allocation map unavailable: {e}");std::process::exit(1);}
        }
        #[cfg(not(windows))] eprintln!("Windows required");
    }else if args.first().and_then(|a|a.to_str())==Some("plan")&&args.len()==3{
        let d=args[1].to_string_lossy().parse::<u32>().expect("Disk number");let p=args[2].to_string_lossy().parse::<u32>().expect("Partition number");
        match moledisk::planner::query(d,p){Ok(t)=>println!("{t:#?}"),Err(e)=>{eprintln!("{e}");std::process::exit(1);}}
    }else if args.first().and_then(|a|a.to_str())==Some("mft")&&args.len()==2{
        #[cfg(windows)] match moledisk::native::mft_diagnostic(&args[1].to_string_lossy(),&AtomicBool::new(false)){
            Ok(m)=>{println!("records,files,directories,extensions,invalid,bytes_read,elapsed_ms,known_file_records,unknown_file_records,partial_logical_bytes,partial_allocated_bytes");println!("{},{},{},{},{},{},{},{},{},{},{}",m.records,m.active_files,m.active_directories,m.extension_records,m.invalid_records,m.bytes_read,m.elapsed_ms,m.known_file_records,m.unknown_file_records,m.diagnostic_logical,m.diagnostic_allocated);}
            Err(e)=>{eprintln!("MFT diagnostic unavailable: {e}");std::process::exit(1);}
        }
        #[cfg(not(windows))] eprintln!("MFT requires Windows");
    }else if args.first().and_then(|a|a.to_str())==Some("journal")&&args.len()==2{
        #[cfg(windows)] {
            let letter=args[1].to_string_lossy();
            let start=std::time::Instant::now();
            match (moledisk::native::journal_checkpoint(&letter),moledisk::native::journal_enumerate(&letter,&AtomicBool::new(false))){
                (Ok(c),Ok((count,batches)))=>println!("journal,{},{},{},{},{}",start.elapsed().as_millis(),count,batches,c.id,c.next),
                (Err(e),_)|(_,Err(e))=>{eprintln!("Journal unavailable: {e}");std::process::exit(1);}
            }
        }
        #[cfg(not(windows))] eprintln!("Journal requires elevated Windows NTFS volume access");
    }else if matches!(args.first().and_then(|a|a.to_str()),Some("index"|"walk"))&&args.len()==2{
        use moledisk::index::{build,Engine};
        let engine=if args[0]=="walk"{Engine::Walker}else{Engine::Auto};
        let p=Arc::new(Progress::default());
        let i=build(&PathBuf::from(&args[1]),engine,p,Arc::new(AtomicBool::new(false)));
        if let Some(ref error)=i.error{eprintln!("{error}");std::process::exit(1);}
        let n=&i.items[0];
        #[cfg(windows)] let peak=moledisk::native::peak_working_set().unwrap_or(0);
        #[cfg(not(windows))] let peak=0u64;
        println!("operation,elapsed_ms,files,logical_bytes,known_allocated_bytes,unknown_allocation,hardlinks,errors,skipped,native_dirs,fallback_dirs,peak_working_set_bytes");
        println!("index,{},{},{},{},{},{},{},{},{},{},{}",i.elapsed_ms,n.files,n.logical,n.allocated,n.unknown_alloc,n.links,i.denied,i.skipped,i.native_dirs,i.fallback_dirs,peak);
    }else if args.first().and_then(|a|a.to_str())==Some("scan")&&args.len()==2{
        let p=Arc::new(Progress::default());
        let r=scan(&PathBuf::from(&args[1]),p.clone(),Arc::new(AtomicBool::new(false)));
        if let Some(error)=r.root_error{eprintln!("{error}");std::process::exit(1);}
        println!("operation,elapsed_ms,files,logical_bytes,errors,skipped");
        println!("scan,{},{},{},{},{}",r.elapsed_ms,p.files.load(Ordering::Relaxed),p.bytes.load(Ordering::Relaxed),p.denied.load(Ordering::Relaxed),p.skipped.load(Ordering::Relaxed));
    }else{eprintln!("Usage: md-bench inventory | md-bench scan <directory> | md-bench index <directory> | md-bench walk <directory> | md-bench journal C: | md-bench mft C: | md-bench allocation C: | md-bench plan <disk> <partition>");std::process::exit(2);}
}
