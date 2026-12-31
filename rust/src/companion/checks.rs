//! End-to-end local pairing. The random test PIN is never saved to the log or a screenshot.
use super::*;
use std::{path::Path, sync::mpsc};

pub struct Check {
    host: Host,
    grants: Grants,
    step: u8,
    pending: Option<mpsc::Receiver<String>>,
    image: Option<mpsc::Receiver<Option<ColorImage>>>,
    last: String,
}

impl Check {
    pub fn new(app: &mut Canvas, ctx: &Context) -> Result<Self, String> {
        let host = Host::start(ctx, LOCAL, ([127, 0, 0, 1], 0).into())?;
        let mut grants = Grants::default();
        let w = &mut app.w;
        app.jump = w.add(BROWSER, ctx);
        w.cards[0]
            .browser
            .navigate(format!("{}/mobile/", host.origin));
        for name in ["QA alpha", "QA beta <em>你好</em>", "QA private"] {
            w.add(0, ctx).ok_or("Missing terminal")?;
            let card = w.cards.last_mut().unwrap();
            assert!(card.session.is_some());
            card.name = name.into();
            card.title_customized = true;
            if name != "QA private" {
                grants.select(card, true);
            }
        }
        Ok(Self {
            host,
            grants,
            step: 0,
            pending: None,
            image: None,
            last: String::new(),
        })
    }
    pub fn frame(&mut self, app: &mut Canvas, ctx: &Context, dir: &Path) -> bool {
        ctx.request_repaint_after(Duration::from_millis(45));
        assert!(
            app.started.elapsed() < Duration::from_secs(220),
            "Mobile step {} stalled. {}",
            self.step,
            self.last
        );
        self.grants.sync(&app.w, self.host.state.approved);
        self.host.poll(ctx, &mut app.w, &[], &mut self.grants);
        let Some(web) = app
            .w
            .cards
            .iter()
            .find(|c| c.kind == BROWSER)
            .and_then(|c| c.browser.visible_web())
        else {
            return false;
        };
        if web.url().ok().as_deref() != Some(&format!("{}/mobile/", self.host.origin)) {
            return false;
        }
        if let Some(rx) = self.image.as_ref() {
            let Ok(img) = rx.try_recv() else { return false };
            let img = img.expect("Mobile screen");
            let pixels = img
                .pixels
                .iter()
                .flat_map(|p| p.to_array())
                .collect::<Vec<_>>();
            image::save_buffer(
                dir.join(format!("mobile-{}.png", self.step)),
                &pixels,
                img.width() as u32,
                img.height() as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            self.image = None;
            self.step += 1;
            return false;
        }
        if let Some(rx) = self.pending.as_ref() {
            let reply = match rx.try_recv() {
                Ok(v) => v,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => {
                    panic!("Script callback lost at step {}", self.step)
                }
            };
            self.pending = None;
            if reply.contains("QA-PASS") {
                eprintln!("Mobile step {} passed", self.step);
                self.last.clear();
                match self.step {
                    0 | 3 | 6 | 10 => {
                        let (tx, rx) = mpsc::channel();
                        self.image = Some(rx);
                        tab_preview::take(web, move |img| {
                            let _ = tx.send(img);
                        });
                        return false;
                    }
                    2 => {
                        assert!(self.host.state.name().is_some());
                        self.host.state.approve_for(Duration::from_secs(3600));
                    }
                    5 => self.grants.input = true,
                    11 => {
                        self.grants.create = true;
                        self.grants.folder =
                            PathBuf::from(&app.w.directory).canonicalize().unwrap();
                    }
                    13 => {
                        assert_eq!(app.w.cards.len(), 5);
                        self.grants.input = false;
                        self.grants.select(
                            app.w.cards.iter().find(|c| c.name == "QA alpha").unwrap(),
                            false,
                        );
                    }
                    15 => {
                        self.host.state.revoke();
                        self.grants.sync(&app.w, false);
                    }
                    17 => {
                        eprintln!(
                            "Mobile pairing, session switching, terminal, grants and revocation passed"
                        );
                        return true;
                    }
                    _ => (),
                }
                self.step += 1;
            } else if self.last != reply {
                eprintln!("Mobile step {} waiting {reply}", self.step);
                self.last = reply;
            }
            return false;
        }
        let step = self.step;
        let check = match step {
            0 => "return !!el('pin')",
            1 => {
                let pin = self.host.state.pairing.pin.as_str();
                if pin.len() != 6 {
                    return false;
                }
                &format!("el('pin').value='{pin}';el('request').click();return true")
            }
            2 => "return el('connection').textContent==='Awaiting desktop approval'",
            3 => {
                "return sessions.length===2 && !document.body.textContent.includes('QA private') && !!el('input') && el('input').hidden && !document.querySelector('.session-title em')"
            }
            4 => {
                "const beta=sessions.find(e=>e.textContent.includes('QA beta'));if(!beta)return false;beta.click();return true"
            }
            5 => "return el('title').textContent==='QA beta <em>你好</em>' && el('input').hidden",
            6 => "return !el('input').hidden && !el('message').disabled",
            7 => {
                r#"el('rename').click();put('new-title','QA renamed 你好');el('save').click();return true"#
            }
            8 => {
                if cfg!(windows) {
                    "if(el('title').textContent!=='QA renamed 你好'||el('message').disabled)return false;put('message',\"echo ('MOBILE_' + 'OK')\");el('send').click();return true"
                } else {
                    "if(el('title').textContent!=='QA renamed 你好'||el('message').disabled)return false;put('message',\"echo 'MOBILE_'OK\");el('send').click();return true"
                }
            }
            9 => {
                "if(!el('text').textContent.includes('MOBILE_OK'))return false;el('raw').click();return true"
            }
            10 => {
                "if(el('terminal').hidden||!el('screen').textContent.includes('MOBILE_OK'))return false;el('terminal').scrollIntoView({block:'center'});return true"
            }
            11 => "if(el('key-up').disabled)return false;el('key-up').click();return true",
            12 => {
                "if(el('create').hidden||el('start').disabled)return false;el('start').click();return true"
            }
            13 => "return sessions.length===3 && el('title').textContent.includes('Terminal')",
            14 => {
                "return sessions.length===2 && !document.body.textContent.includes('QA alpha') && el('input').hidden"
            }
            15 => "return el('connection').textContent==='Connected'",
            16 => {
                "if(el('connection').textContent!=='Reconnecting'||!el('message').disabled)return false;el('forget').click();return true"
            }
            _ => "return !!el('pin') && !document.body.textContent.includes('MOBILE_OK')",
        };
        let command = format!(
            r#"(()=>{{const el=id=>document.getElementById(id),sessions=[...document.querySelectorAll('.session-select')],put=(id,v)=>{{el(id).value=v;el(id).dispatchEvent(new Event('input',{{bubbles:true}}))}};try{{if((()=>{{{check}}})())return 'QA-PASS';return [el('connection')?.textContent,el('alert')?.textContent,el('body')?.textContent.includes('Could not load'),sessions.length,!!el('pin'),typeof WebAssembly,window.isSecureContext,document.hidden].join('|')}}catch(e){{return e.name}}}})()"#
        );
        let (tx, rx) = mpsc::sync_channel(1);
        web.evaluate_script_with_callback(&command, move |data| {
            let _ = tx.try_send(data);
        })
        .unwrap();
        self.pending = Some(rx);
        false
    }
}
