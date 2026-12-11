import { spawn, execFileSync } from "node:child_process";
const BIN = "/home/node/Documents/GitHub/telegram-rust-desktop/src-tauri/target/release/telegram-rust-desktop";
const xvfb = spawn("Xvfb", [":99", "-screen", "0", "1400x950x24"], { stdio: "ignore" });
await new Promise(r=>setTimeout(r,1500));
const wait = async(ms)=> new Promise(r=>setTimeout(r,ms));
function mkEnv(home){ const e = { ...process.env, DISPLAY: ":99", LIBGL_ALWAYS_SOFTWARE: "1", WEBKIT_DISABLE_DMABUF_RENDERER: "1", GDK_BACKEND: "x11", HOME: home, XDG_DATA_HOME: home+"/.local/share", XDG_CACHE_HOME: home+"/.cache", XDG_CONFIG_HOME: home+"/.config" }; delete e.WAYLAND_DISPLAY; return e; }
async function launch(home){ const env = mkEnv(home); const app = spawn(BIN, [], { env, stdio: ["ignore","pipe","pipe"] }); let err=""; app.stderr.on("data", d=>{ err+=d; }); await wait(15000); return {app, env, getErr:()=>err}; }
const xd = (env,...args)=> execFileSync("xdotool", args, { env, stdio: "ignore" });
const click = async(env,x,y)=>{ xd(env,"mousemove",String(x),String(y),"click","1"); };
const shot = (path)=> execFileSync("import", ["-display", ":99", "-window", "root", path]);
try{
 const s1 = await launch("/tmp/opencode/fresh8");
 shot("spike-evidence/32-tauri-phone.png");
 xd(s1.env,"type","--delay","40","+15550001234"); await wait(800);
 await click(s1.env,640,575); await wait(4000);
 shot("spike-evidence/33-tauri-code.png");
 xd(s1.env,"type","--delay","40","12345"); await wait(800);
 await click(s1.env,640,575); await wait(7000);
 shot("spike-evidence/34-tauri-dialogs.png");
 await click(s1.env,180,190); await wait(4500);
 shot("spike-evidence/35-tauri-chat-open.png");
 await click(s1.env,800,765); await wait(700);
 xd(s1.env,"type","--delay","40","hello from tauri gui test"); await wait(700); xd(s1.env,"key","Return"); await wait(4000);
 shot("spike-evidence/36-tauri-after-send.png");
 console.log("FLOW1 alive=", s1.app.exitCode===null, "err:", s1.getErr().slice(-300));
 s1.app.kill("SIGTERM"); await wait(1000); s1.app.kill("SIGKILL");
 const s2 = await launch("/tmp/opencode/fresh9");
 await click(s2.env,640,620); await wait(6000);
 shot("spike-evidence/37-tauri-qr.png");
 console.log("FLOW2_QR alive=", s2.app.exitCode===null, "err:", s2.getErr().slice(-300));
 s2.app.kill("SIGTERM"); await wait(800); s2.app.kill("SIGKILL");
 const s3 = await launch(process.env.HOME);
 shot("spike-evidence/38-tauri-defaulthome.png");
 console.log("FLOW3_DEFAULT alive=", s3.app.exitCode===null, "err:", s3.getErr().slice(-300));
 s3.app.kill("SIGTERM"); await wait(800); s3.app.kill("SIGKILL");
}catch(e){ console.log("DRIVE_FAIL", String(e).slice(0,400)); }
xvfb.kill("SIGKILL");
