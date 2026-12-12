import sys
p=sys.argv[1]+'/src/window/build.rs'; s=open(p,encoding='utf-8',newline='').read()
a='    let multiple = jobs.len() > 1;'
nl='\r\n' if a+'\r\n' in s else '\n'
assert s.count(a)==1
s=s.replace(a, a+nl+'    // C84-TEMP measurement hook (never commit): answer the folder chooser.'+nl+'    if let (true, Some(dir)) = (multiple, std::env::var_os("PIC_C84_EXPORT_DIR")) {'+nl+'        start_photo_export_folder(progress, jobs, dir.into(), max_edge, quality, format, true);'+nl+'        return;'+nl+'    }')
open(p,'w',encoding='utf-8',newline='').write(s)
