//! Standalone std-only protocol fixture; compiled locally by adapter_transport tests.
//! No model, credentials, network, subprocesses, or repository mutations.
use std::io::{self,BufRead,Write};
fn id(line:&str)->String {
    let rest=line.split("\"id\":\"").nth(1).expect("transport identity");
    let value=rest.split('"').next().unwrap();
    assert!(value.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'));
    value.to_owned()
}
fn response(output:&mut impl Write,id:&str,ending:&str) {
    write!(output,"{{\"type\":\"response\",\"id\":\"{id}\",\"success\":true,\"data\":{{\"echo\":\"{id}\"}}}}{ending}").unwrap();output.flush().unwrap();
}
fn quoted_field<'a>(line:&'a str,key:&str)->&'a str {
    let needle=format!("\"{key}\":");let start=line.find(&needle).unwrap()+needle.len();assert_eq!(line.as_bytes()[start],b'"');let mut escaped=false;
    for (offset,byte) in line.as_bytes()[start+1..].iter().enumerate(){if escaped{escaped=false;}else if *byte==b'\\'{escaped=true;}else if *byte==b'"'{return &line[start..start+offset+2];}}panic!("unterminated fixture input string");
}
fn prompt_reply(output:&mut impl Write,id:&str,disposition:&str) {writeln!(output,"{{\"type\":\"response\",\"id\":\"{id}\",\"command\":\"prompt\",\"success\":true,\"data\":{{\"disposition\":\"{disposition}\"}}}}").unwrap();output.flush().unwrap();}
fn context_id<'a>(message:&'a str,key:&str)->&'a str{let needle=format!("\\\"{key}\\\":\\\"");let value=message.split(&needle).nth(1).unwrap().split("\\\"").next().unwrap();assert!(value.bytes().all(|b|b.is_ascii_alphanumeric()||b"-._".contains(&b)));value}
fn native_argument(key:&str)->Option<String>{let args=std::env::args().collect::<Vec<_>>();args.windows(2).find(|pair|pair[0]==key).map(|pair|pair[1].clone())}
fn quoted(text:&str)->String{let mut out=String::from("\"");for ch in text.chars(){match ch{'\"'=>out.push_str("\\\""),'\\'=>out.push_str("\\\\"),'\n'=>out.push_str("\\n"),'\r'=>out.push_str("\\r"),'\t'=>out.push_str("\\t"),ch if ch.is_control()=>out.push_str(&format!("\\u{:04x}",ch as u32)),ch=>out.push(ch)}}out.push('\"');out}
fn session_file()->Option<std::path::PathBuf>{native_argument("--session-dir").map(|directory|std::path::PathBuf::from(directory).join("session.jsonl"))}
fn persist_user(message:&str){if let Some(file)=session_file(){let history=std::fs::read_to_string(&file).unwrap();let parent=history.lines().rev().find(|line|!line.contains("\"type\":\"session\"")).map(|line|quoted_field(line,"id").to_owned()).unwrap_or_else(||"null".into());let mut file=std::fs::OpenOptions::new().append(true).open(file).unwrap();writeln!(file,"{{\"type\":\"message\",\"id\":{},\"parentId\":{parent},\"timestamp\":\"2026-12-12T00:00:00.000Z\",\"message\":{{\"role\":\"user\",\"content\":{message},\"timestamp\":1}}}}",quoted(&format!("fixture-user-{}",std::process::id()))).unwrap();file.sync_all().unwrap();}}
fn marker(){if let Ok(directory)=std::env::var("ADM_FIXTURE_STATE_DIR"){std::fs::write(std::path::Path::new(&directory).join(std::process::id().to_string()),b"settled").unwrap();}}
fn native_turn(output:&mut impl Write,message:&str,settle:bool,structured:bool) {
    output.write_all(b"{\"type\":\"message_end\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"cached prior visit result\"}]}}\n{\"type\":\"agent_settled\",\"aborted\":false}\n").unwrap();
    writeln!(output,"{{\"type\":\"agent_start\"}}\n{{\"type\":\"message_end\",\"message\":{{\"role\":\"user\",\"content\":{message},\"timestamp\":1}}}}").unwrap();
    let body=br#"{"type":"message_update","message":{"role":"assistant"},"assistantMessageEvent":{"type":"text_delta","delta":"{\"outcome\":\"done\"}"}}
{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"authoritative final"}],"api":"fixture","provider":"provider","model":"model","stopReason":"stop","usage":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"totalTokens":0,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}},"timestamp":2}}
{"type":"agent_end","messages":[],"willRetry":false}
"#;
    let body=String::from_utf8_lossy(body);let text=if structured {format!("{{\\\"version\\\":1,\\\"run\\\":\\\"{}\\\",\\\"operation\\\":\\\"{}\\\",\\\"visit\\\":\\\"{}\\\",\\\"outcome\\\":\\\"done\\\"}}",context_id(message,"run"),context_id(message,"operation"),context_id(message,"visit"))}else{"authoritative final".into()};if let Some(file)=session_file()&&std::env::var("ADM_FIXTURE_MODE").as_deref()!=Ok("driver-no-history"){ let history=std::fs::read_to_string(&file).unwrap();let parent=history.lines().rev().find(|line|!line.contains("\"type\":\"session\"")).map(|line|quoted_field(line,"id").to_owned()).unwrap_or_else(||"null".into());let user=format!("fixture-user-{}",std::process::id());let assistant=format!("fixture-assistant-{}",std::process::id());let mut file=std::fs::OpenOptions::new().append(true).open(file).unwrap();writeln!(file,"{{\"type\":\"message\",\"id\":{},\"parentId\":{parent},\"timestamp\":\"2026-12-12T00:00:00.000Z\",\"message\":{{\"role\":\"user\",\"content\":{message},\"timestamp\":1}}}}",quoted(&user)).unwrap();writeln!(file,"{{\"type\":\"message\",\"id\":{},\"parentId\":{},\"timestamp\":\"2026-12-12T00:00:00.000Z\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"{text}\"}}],\"stopReason\":\"stop\",\"timestamp\":2}}}}",quoted(&assistant),quoted(&user)).unwrap();file.sync_all().unwrap();}output.write_all(body.replace("authoritative final",&text).replace("\"provider\":\"provider\"",&format!("\"provider\":{}",quoted(&native_argument("--provider").unwrap_or_else(||"provider".into())))).as_bytes()).unwrap();
    if settle{output.write_all(b"{\"type\":\"agent_settled\",\"aborted\":false}\n").unwrap();}output.flush().unwrap();
}
fn command_fixture(args:&[String]){
    match args.get(2).map(String::as_str).unwrap_or("") {
        "echo"=>{let report=format!("{{\"argv0\":{},\"arguments\":[{}],\"cwd\":{},\"value\":{},\"ambientHome\":{}}}",quoted(&args[0]),args[4..].iter().map(|arg|quoted(arg)).collect::<Vec<_>>().join(","),quoted(std::env::current_dir().unwrap().to_str().unwrap()),quoted(&std::env::var("ADM_LITERAL_VALUE").unwrap_or_default()),std::env::var_os("HOME").is_some());std::fs::write(&args[3],report).unwrap();},
        "exit"=>std::process::exit(args[3].parse().unwrap()),
        "wait-exit"=>{std::fs::write(&args[3],b"ready").unwrap();while !std::path::Path::new(&args[4]).exists(){std::thread::sleep(std::time::Duration::from_millis(1));}std::fs::remove_file(&args[4]).unwrap();},
        "signal"=>{unsafe extern "C"{fn raise(signal:i32)->i32;}unsafe{raise(args[3].parse().unwrap());}panic!("expected native signal termination");},
        "flood-hold"|"hold"=>{if args[2]=="flood-hold"{io::stdout().write_all(&vec![b'o';2*1024*1024]).unwrap();io::stderr().write_all(&vec![b'e';2*1024*1024]).unwrap();}std::fs::write(&args[3],b"ready").unwrap();loop{std::thread::sleep(std::time::Duration::from_millis(10));}},
        _=>panic!("unknown harmless command fixture")
    }
}
fn main() {
    let args=std::env::args().collect::<Vec<_>>();if args.get(1).map(String::as_str)==Some("--command"){command_fixture(&args);return;}
    let mode=std::env::var("ADM_FIXTURE_MODE").unwrap_or_else(|_|std::env::args().nth(1).unwrap_or_default());if mode=="--version"{println!("1.6.1");return;}
    let stdin=io::stdin();let mut output=io::stdout().lock();let mut held=None;let mut auto_compaction=true;let mut held_prompt=None;let mut prompt_count=0;let mut clear_count=0;let mut retry_count=0;let mut abort_count=0;let mut state_count=0;let mut held_abort:Option<String>=None;let mut held_state:Option<String>=None;let mut late_message:Option<String>=None;let mut driver_busy=false;let mut driver_pending:Option<String>=None;
    for line in stdin.lock().lines() {
        let line=line.unwrap();let request_id=id(&line);
        if line.contains("\"type\":\"hold\""){held=Some(request_id);continue;}
        if line.contains("\"type\":\"release\""){response(&mut output,&request_id,"\n");if let Some(old)=held.take(){response(&mut output,&old,"\n");}continue;}
        if (mode.starts_with("profile")||mode.starts_with("control")) && line.contains("\"type\":\"prompt\""){panic!("profile setup must not prompt");}
        if (mode.starts_with("turn")||mode.starts_with("driver")) && line.contains("\"type\":\"prompt\"") {
            if mode.starts_with("driver"){assert_eq!(prompt_count,0,"scope fixture forbids future business admission");prompt_count+=1;prompt_reply(&mut output,&request_id,"started");let message=quoted_field(&line,"message");
                if mode=="driver-gated"{driver_busy=true;driver_pending=Some(message.to_owned());continue;}
                if mode=="driver-pause"{driver_busy=true;if message.starts_with("\"ADM explicitly authorized continuation"){driver_pending=Some(message.to_owned());}else{persist_user(message);writeln!(output,"{{\"type\":\"agent_start\"}}\n{{\"type\":\"message_end\",\"message\":{{\"role\":\"user\",\"content\":{message},\"timestamp\":1}}}}").unwrap();output.flush().unwrap();}continue;}
                native_turn(&mut output,message,true,true);marker();continue;}
            prompt_count+=1;
            if mode=="turn-handled" {prompt_reply(&mut output,&request_id,"handled");continue;}
            if mode=="turn-rejected" {writeln!(output,"{{\"type\":\"response\",\"id\":\"{request_id}\",\"command\":\"prompt\",\"success\":false,\"error\":\"PRIVATE-NATIVE-ERROR\"}}").unwrap();output.flush().unwrap();continue;}
            if mode=="turn-json-late"{late_message=Some(quoted_field(&line,"message").to_owned());prompt_reply(&mut output,&request_id,"started");continue;}
            native_turn(&mut output,quoted_field(&line,"message"),mode!="turn-unsettled",mode=="turn-json");held_prompt=Some(request_id);continue;
        }
        if line.contains("\"type\":\"release_turn\""){if let Some(message)=late_message.take(){native_turn(&mut output,&message,true,true);}response(&mut output,&request_id,"\n");continue;}
        if line.contains("\"type\":\"release_acceptance\"") {
            if let Some(id)=held_prompt.take(){prompt_reply(&mut output,&id,if mode=="turn-queued"{"queued"}else{"started"});}response(&mut output,&request_id,"\n");continue;
        }
        if line.contains("\"type\":\"release_settle\"") {output.write_all(b"{\"type\":\"agent_settled\",\"aborted\":false}\n").unwrap();response(&mut output,&request_id,"\n");continue;}
        if line.contains("\"type\":\"prompt_count\"") {writeln!(output,"{{\"type\":\"response\",\"id\":\"{request_id}\",\"success\":true,\"data\":{{\"count\":{prompt_count}}}}}").unwrap();output.flush().unwrap();continue;}
        if line.contains("\"type\":\"control_counts\""){writeln!(output,"{{\"type\":\"response\",\"id\":\"{request_id}\",\"success\":true,\"data\":{{\"clear\":{clear_count},\"retry\":{retry_count},\"abort\":{abort_count},\"state\":{state_count}}}}}").unwrap();output.flush().unwrap();continue;}
        if line.contains("\"type\":\"release_abort\""){if let Some(old)=held_abort.take(){writeln!(output,"{{\"type\":\"response\",\"id\":\"{old}\",\"command\":\"abort\",\"success\":true}}").unwrap();}response(&mut output,&request_id,"\n");continue;}
        if line.contains("\"type\":\"release_inspection\""){if let Some(old)=held_state.take(){let state=include_str!("../pi/1.6.1/get-state.json").lines().collect::<String>().replace("fixture-state",&old);writeln!(output,"{state}").unwrap();}response(&mut output,&request_id,"\n");continue;}
        if line.contains("\"type\":\"get_state\"") {
            if let Some(message)=&driver_pending && std::env::var("ADM_FIXTURE_STATE_DIR").ok().is_some_and(|dir|{let path=std::path::Path::new(&dir).join(if mode=="driver-gated"{format!("release-{}",context_id(message,"node"))}else{"release".into()});if path.exists(){if mode=="driver-gated"{std::fs::remove_file(path).unwrap();}true}else{false}}){native_turn(&mut output,&driver_pending.take().unwrap(),true,true);driver_busy=false;marker();}
            state_count+=1;if mode=="control-stalled-inspect"&&state_count==1{held_state=Some(request_id);continue;}
            if mode=="profile-no-state" {writeln!(output,"{{\"type\":\"response\",\"id\":\"{request_id}\",\"command\":\"get_state\",\"success\":true,\"data\":{{}}}}").unwrap();}
            else {let mut state=include_str!("../pi/1.6.1/get-state.json").lines().collect::<String>().replace("fixture-state",&request_id);
                if let Some(provider)=native_argument("--provider"){state=state.replace("\"provider\": \"provider\"",&format!("\"provider\": {}",quoted(&provider)));}
                if let Some(thinking)=native_argument("--thinking"){if mode!="driver-ignore-thinking"{state=state.replace("\"thinkingLevel\": \"off\"",&format!("\"thinkingLevel\": {}",quoted(&thinking)));state=state.replace("\"api\": \"fixture\"","\"api\": \"fixture\", \"maxTokens\": 512");}}
                if let Some(session)=native_argument("--session-id"){state=state.replace("\"sessionId\": \"session\"",&format!("\"sessionId\": {}",quoted(&session)));}
                if let Some(file)=session_file(){state=state.replace("\"sessionFile\": \"/owned/sessions/session.jsonl\"",&format!("\"sessionFile\": {}",quoted(file.to_str().unwrap())));}
                if auto_compaction || mode=="profile-ignored-compaction" {state=state.replace("\"autoCompactionEnabled\": false","\"autoCompactionEnabled\": true");}
                if mode=="profile-bad-session" {state=state.replace("\"sessionId\": \"session\"","\"sessionId\": \"foreign\"");}
                if mode=="profile-bad-model" {state=state.replace("\"id\": \"model\"","\"id\": \"fuzzy-match\"");}
                if mode=="profile-active"||driver_busy {state=state.replace("\"isStreaming\": false","\"isStreaming\": true");}
                writeln!(output,"{state}").unwrap();}
            output.flush().unwrap();continue;
        }
        let mut controlled=false;
        for command in ["set_auto_retry","set_auto_compaction","abort_retry","clear_queue","abort"] {
            if !line.contains(&format!("\"type\":\"{command}\"")){continue;}
            controlled=true;
            if command=="abort"&&(mode=="driver-pause"||mode=="driver-gated")&&prompt_count>0{driver_busy=false;driver_pending=None;marker();}
            if command=="clear_queue"{clear_count+=1;}if command=="abort_retry"{retry_count+=1;}if command=="abort"{abort_count+=1;}
            if mode=="control-delayed-abort"&&command=="abort"{held_abort=Some(request_id.clone());break;}
            if (mode=="profile-no-queue" && command=="clear_queue") || (mode=="profile-no-abort" && command=="abort") || (mode=="control-no-clear" && command=="clear_queue") {
                writeln!(output,"{{\"type\":\"response\",\"id\":\"{request_id}\",\"command\":\"{command}\",\"success\":false,\"error\":\"PRIVATE-NATIVE-ERROR\"}}").unwrap();
            } else if command=="clear_queue" {
                let steering=if mode=="profile-queued"{"[\"unmanaged\"]"}else{"[]"};
                writeln!(output,"{{\"type\":\"response\",\"id\":\"{request_id}\",\"command\":\"clear_queue\",\"success\":true,\"data\":{{\"steering\":{steering},\"followUp\":[]}}}}").unwrap();
            } else {if command=="set_auto_compaction"{auto_compaction=false;}
                writeln!(output,"{{\"type\":\"response\",\"id\":\"{request_id}\",\"command\":\"{command}\",\"success\":true}}").unwrap();}
            output.flush().unwrap();break;
        }
        if controlled{continue;}
        if line.contains("\"type\":\"get_commands\""){
            if mode=="profile-no-resources" {writeln!(output,"{{\"type\":\"response\",\"id\":\"{request_id}\",\"command\":\"get_commands\",\"success\":false,\"error\":\"missing resources\"}}").unwrap();}
            else {writeln!(output,"{{\"type\":\"response\",\"id\":\"{request_id}\",\"command\":\"get_commands\",\"success\":true,\"data\":{{\"commands\":[]}}}}").unwrap();}output.flush().unwrap();continue;}
        if line.contains("\"type\":\"unicode\""){writeln!(output,"{{\"type\":\"text\",\"text\":\"a\u{2028}b\u{2029}c\"}}").unwrap();}
        if line.contains("\"type\":\"crlf\""){response(&mut output,&request_id,"\r\n");continue;}
        if line.contains("\"type\":\"split\""){
            let text=format!("{{\"type\":\"response\",\"id\":\"{request_id}\",\"success\":true}}\n");
            for chunk in text.as_bytes().chunks(3){output.write_all(chunk).unwrap();output.flush().unwrap();std::thread::sleep(std::time::Duration::from_millis(1));}continue;
        }
        if line.contains("\"type\":\"stderr\""){let mut errors=io::stderr().lock();errors.write_all(&vec![b'z';131072]).unwrap();errors.write_all(b"PRIVATE-DIAGNOSTIC-END").unwrap();errors.flush().unwrap();}
        if line.contains("\"type\":\"malformed\""){output.write_all(b"{invalid}\n").unwrap();output.flush().unwrap();continue;}
        if line.contains("\"type\":\"duplicate\""){output.write_all(b"{\"type\":\"event\",\"x\":1,\"x\":2}\n").unwrap();output.flush().unwrap();continue;}
        if line.contains("\"type\":\"oversized\""){output.write_all(&vec![b'x';2*1024*1024]).unwrap();output.write_all(b"\n").unwrap();output.flush().unwrap();continue;}
        if line.contains("\"type\":\"truncated\""){output.write_all(b"{\"type\":\"event\"").unwrap();output.flush().unwrap();return;}
        if line.contains("\"type\":\"eof\""){return;}
        if line.contains("\"type\":\"unmatched\""){response(&mut output,"foreign","\n");continue;}
        if line.contains("\"type\":\"both_flood\""){
            let diagnostic=std::thread::spawn(||{io::stderr().lock().write_all(&vec![b'z';1024*1024]).unwrap();});
            for _ in 0..16384{output.write_all(b"{\"type\":\"event\"}\n").unwrap();}output.flush().unwrap();diagnostic.join().unwrap();continue;
        }
        if line.contains("\"type\":\"flood\""){for _ in 0..1024{output.write_all(b"{\"type\":\"event\"}\n").unwrap();}output.flush().unwrap();continue;}
        if line.contains("\"type\":\"no_response\""){continue;}
        response(&mut output,&request_id,"\n");
    }
}
