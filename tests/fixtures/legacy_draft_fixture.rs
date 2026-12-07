// Compile alongside the verified alpha.7 drafts.rs; create the BMP and receipt in place.
#[path = "drafts.rs"] mod drafts;
fn main() {
    let mut args=std::env::args_os().skip(1);let action=args.next().unwrap();let root=std::path::PathBuf::from(args.next().unwrap());
    assert!(args.next().is_none()); assert_eq!(root.parent(),Some(std::env::temp_dir().as_path()));
    let id=root.file_name().unwrap().to_str().unwrap().strip_prefix("Highlight-Setup-Test-").unwrap(); assert!(id.len()==32 && id.bytes().all(|b|b.is_ascii_hexdigit()));
    let db=root.join("App path/settings");let dir=root.join("old drafts");
    if action=="create" {drafts::save(&db,&dir,2,2,&[0x104080,0xffc010,0x20c000,0xd03060]).unwrap();}
    else {assert_eq!(action,"verify");}
    assert_eq!(drafts::list(&db,&dir).unwrap().len(),1);
}
