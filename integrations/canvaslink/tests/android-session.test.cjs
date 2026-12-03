'use strict';
const assert = require('node:assert/strict');
const {spawnSync} = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');

test('offline restore retries without erasing pairing and timed-out polling releases the screen', t => {
  const java = process.env.JAVA_HOME ? path.join(process.env.JAVA_HOME, 'bin', 'java') : 'java';
  if (spawnSync(java, ['-version']).status !== 0) return t.skip('JDK 11+ required for Android method fixture');
  const activity = fs.readFileSync(path.join(__dirname, '../android/src/io/nexcore/canvaslink/MainActivity.java'), 'utf8');
  function methods(first, after) {
    const start = activity.indexOf(first);
    const end = activity.indexOf(after, start);
    assert.ok(start >= 0 && end > start);
    return activity.slice(start, end).replaceAll('@JavascriptInterface ', '');
  }
  // Run the production code with deterministic scheduling and no Android device.
  const helpers = methods('private void cancelRestoreRetry()', 'public final class Bridge');
  const bridge = methods('@JavascriptInterface public void restore()', '@JavascriptInterface public void diagnostics(');
  const fixture = `
import java.io.IOException;
import java.util.*;
import java.util.concurrent.TimeUnit;
class SessionTest {
  static class JSONObject extends HashMap<String,Object> {
    public JSONObject put(String k,Object v){super.put(k,v);return this;}
    String getString(String k){return (String)get(k);}
    long getLong(String k){return (Long)get(k);}
    JSONArray getJSONArray(String k){return new JSONArray();}
  }
  static class JSONArray {int length(){return 0;} JSONObject getJSONObject(int i){throw new AssertionError();}}
  static class Vault {JSONObject data; JSONObject load(){return data;} void clear(){data=null;}}
  static class WindowManager {static class LayoutParams {static int FLAG_KEEP_SCREEN_ON=128;}}
  static class Window {int flags;void addFlags(int n){flags|=n;}void clearFlags(int n){flags&=~n;}}
  static class android {static class os {static class SystemClock {static long now;static long elapsedRealtime(){return now;}}}}
  static class Srp {static byte[] bytes(String s){return new byte[s.length()/2];}}
  static class Ticket {
    boolean canceled;Runnable task; Ticket(Runnable r){task=r;}
    void cancel(boolean ignored){canceled=true;} void run(){if(!canceled)task.run();}
  }
  static class Scheduler {
    void execute(Runnable r){r.run();}
    Ticket schedule(Runnable r,long delay,TimeUnit u){return new Ticket(r);}
    Ticket scheduleWithFixedDelay(Runnable r,long a,long b,TimeUnit u){return new Ticket(r);}
  }
  Scheduler network=new Scheduler(); Ticket restoreRetry,polling; Vault vault=new Vault(); Window window=new Window();
  Window getWindow(){return window;} void runOnUiThread(Runnable r){r.run();}
  String base,id; byte[] key;long received,sent,networkFailureAt;int errors;boolean destroyed,offline,revoked;
  List<String> events=new ArrayList<>();void emit(String type,Object value){events.add(type);}
  String localBase(String host){return "http://"+host;}void reserve(){}
  JSONObject exchange(JSONObject q) throws Exception {
    if(offline)throw new IOException("unreachable");if(revoked)throw new Exception("rejected");return new JSONObject();
  }
  void seed(){vault.data=new JSONObject().put("host","127.0.0.1:3499").put("id","a".repeat(32)).put("key","ab".repeat(32)).put("counter",10000L);}
  ${helpers}
  ${bridge}
  static void check(boolean ok,String message){if(!ok)throw new AssertionError(message);}
  public static void main(String[] args) {
    SessionTest a=new SessionTest();a.seed();a.offline=true;a.restore();
    check(a.vault.data!=null && a.events.equals(List.of("network")) && a.window.flags==0, "offline restore lost pairing or announced a connection");
    a.offline=false;a.restoreRetry.run();
    check(a.vault.data!=null && a.events.contains("paired") && a.window.flags==128, "saved pairing did not recover");
    a.offline=true;android.os.SystemClock.now=1000;a.polling.run();android.os.SystemClock.now=62000;a.polling.run();
    check(a.polling.canceled && a.id==null && a.events.contains("disconnected") && a.window.flags==0, "disconnected screen remains awake");
    SessionTest b=new SessionTest();b.seed();b.offline=true;b.restore();Ticket pending=b.restoreRetry;
    b.disconnect();b.offline=false;pending.run();
    check(pending.canceled && b.vault.data==null && !b.events.contains("paired"), "disconnect allowed a stale retry");
    SessionTest c=new SessionTest();c.seed();c.revoked=true;c.restore();
    check(c.vault.data==null && c.restoreRetry==null, "rejected pairing was retained");
  }
}`;
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'canvaslink-session-'));
  t.after(() => fs.rmSync(dir, {recursive:true, force:true}));
  const source = path.join(dir, 'SessionTest.java');
  fs.writeFileSync(source, fixture);
  const result = spawnSync(java, [source], {encoding:'utf8'});
  assert.equal(result.status, 0, result.stderr);
});
