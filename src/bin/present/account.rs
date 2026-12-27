//! Settings → Account: the signed-in state and what the section shows. Network work goes
//! through `sync_client` on a background thread, one job at a time; library sync will use
//! `sync_client` directly, not this.

use crate::sync_client::{check_server, AccountChange, AdminAccount, Client, Me, Refused};
use std::sync::{Arc, Mutex};

/// What the section is busy with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Loading,
    Connecting,
    SigningIn,
    SigningOut,
    ChangingPassword,
    RemovingDevice,
    AddingAccount,
    ResettingPassword,
    ChangingAccount,
}

impl Job {
    pub fn label(self) -> &'static str {
        match self {
            Job::Loading => "Loading…",
            Job::Connecting => "Connecting…",
            Job::SigningIn => "Signing in…",
            Job::SigningOut => "Signing out…",
            Job::ChangingPassword => "Changing the password…",
            Job::RemovingDevice => "Signing out the computer…",
            Job::AddingAccount => "Adding the account…",
            Job::ResettingPassword => "Resetting the password…",
            Job::ChangingAccount => "Saving…",
        }
    }
}

/// Everything the Account section shows.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct View {
    pub server: String,
    pub signed_in: bool,
    pub me: Me,
    /// Everyone's accounts (admins).
    pub accounts: Vec<AdminAccount>,
    pub busy: Option<Job>,
    pub error: Option<String>,
    pub notice: Option<String>,
    /// A password the server made up, shown once: (for whom, password).
    pub made_up: Option<(String, String)>,
    /// The last job that worked, with a count so each success is seen once.
    pub done: Option<(Job, u64)>,
}

pub struct Account {
    view: Mutex<View>,
    token: Mutex<Option<String>>,
    device_name: String,
    /// Keeps the server's address in this computer's settings (None: no server).
    save_server: Box<dyn Fn(Option<&str>) + Send + Sync>,
    changed: Box<dyn Fn() + Send + Sync>,
}

impl Account {
    /// Starts signed out; a saved sign-in is read from the keychain in the background (the
    /// keychain may ask permission, which must not hold up the window).
    /// `earlier` is the server that builds before 0.86.0 filled in and didn't save: a computer still
    /// signed in to it keeps it.
    pub fn new(
        server: Option<String>,
        earlier: Option<String>,
        device_name: String,
        save_server: impl Fn(Option<&str>) + Send + Sync + 'static,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Account> {
        let server = server.and_then(|s| check_server(&s).ok()).unwrap_or_default();
        let a = Arc::new(Account {
            view: Mutex::new(View { server, ..Default::default() }),
            token: Mutex::new(None),
            device_name,
            save_server: Box::new(save_server),
            changed: Box::new(changed),
        });
        a.job(Job::Loading, |a| {
            let mut server = a.view.lock().unwrap().server.clone();
            if server.is_empty() {
                let signed_in = |s: &String| crate::keychain::get(s).is_some();
                let Some(kept) = earlier.and_then(|s| check_server(&s).ok()).filter(signed_in) else { return Ok(None) };
                a.use_server(&kept);
                server = kept;
            }
            let Some(token) = crate::keychain::get(&server) else { return Ok(None) };
            *a.token.lock().unwrap() = Some(token);
            a.view.lock().unwrap().signed_in = true;
            a.load().map(|_| None)
        });
        a
    }

    pub fn view(&self) -> View {
        self.view.lock().unwrap().clone()
    }

    /// Requests with this computer's sign-in (None when signed out), for library sync.
    pub fn signed_in_client(&self) -> Option<Client> {
        self.token.lock().unwrap().as_ref()?;
        Some(self.client())
    }

    /// The same, but also None while this computer is signing out.
    pub fn staying_client(&self) -> Option<Client> {
        let server = {
            let v = self.view.lock().unwrap();
            if !v.signed_in || v.busy == Some(Job::SigningOut) {
                return None;
            }
            v.server.clone()
        };
        self.signed_in_client().filter(|c| c.server == server)
    }

    pub fn device_name(&self) -> String {
        self.device_name.clone()
    }

    fn client(&self) -> Client {
        Client::new(self.view.lock().unwrap().server.clone(), self.token.lock().unwrap().clone())
    }

    /// Runs `job` on a background thread. Its error is shown; a refused sign-in signs this
    /// computer out. Returns false when another job is running (buttons are off then).
    fn job(self: &Arc<Self>, kind: Job, job: impl FnOnce(&Arc<Account>) -> Result<Option<String>, Refused> + Send + 'static) -> bool {
        {
            let mut v = self.view.lock().unwrap();
            if v.busy.is_some() {
                return false;
            }
            v.busy = Some(kind);
            v.error = None;
            v.notice = None;
        }
        (self.changed)();
        let me = self.clone();
        std::thread::spawn(move || {
            let result = job(&me);
            if let Err(Refused::SignedOut(_)) = &result {
                me.forget();
            }
            {
                let mut v = me.view.lock().unwrap();
                v.busy = None;
                match result {
                    Ok(notice) => {
                        v.notice = notice;
                        let n = v.done.map_or(1, |(_, n)| n + 1);
                        v.done = Some((kind, n));
                    }
                    Err(e) => v.error = Some(e.message()),
                }
            }
            (me.changed)();
        });
        true
    }

    /// Signs this computer out locally (the keychain is touched with no lock held).
    fn forget(&self) {
        let server = {
            let mut v = self.view.lock().unwrap();
            v.signed_in = false;
            v.me = Me::default();
            v.accounts.clear();
            v.made_up = None;
            v.server.clone()
        };
        *self.token.lock().unwrap() = None;
        crate::keychain::delete(&server);
    }

    /// Reloads this account (and everyone's, for admins).
    fn load(&self) -> Result<(), Refused> {
        let c = self.client();
        let me = c.me()?;
        let accounts = if me.user.admin { c.accounts()? } else { Vec::new() };
        let mut v = self.view.lock().unwrap();
        v.me = me;
        v.accounts = accounts;
        Ok(())
    }

    fn use_server(&self, server: &str) {
        self.view.lock().unwrap().server = server.to_string();
        (self.save_server)((!server.is_empty()).then_some(server));
    }

    /// Takes a server's address as typed once a sync server answers there.
    pub fn connect(self: &Arc<Self>, typed: String) {
        self.job(Job::Connecting, move |a| {
            let server = check_server(&typed)?;
            if a.view.lock().unwrap().signed_in {
                return Err("Sign out before changing the server.".to_string().into());
            }
            Client::new(server.clone(), None).hello()?;
            a.use_server(&server);
            Ok(None)
        });
    }

    /// Goes back to working without a server (signed out only).
    pub fn remove_server(&self) {
        {
            let v = self.view.lock().unwrap();
            if v.signed_in || v.busy.is_some() {
                return;
            }
        }
        self.use_server("");
        self.clear_error();
    }

    pub fn clear_error(&self) {
        self.view.lock().unwrap().error = None;
        (self.changed)();
    }

    pub fn sign_in(self: &Arc<Self>, email: String, password: String) {
        let device = self.device_name.clone();
        self.job(Job::SigningIn, move |a| {
            if email.trim().is_empty() || password.is_empty() {
                return Err("Enter your email and password.".to_string().into());
            }
            let server = a.view.lock().unwrap().server.clone();
            if server.is_empty() {
                return Err("Add your sync server first.".to_string().into());
            }
            let token = Client::new(server.clone(), None).login(&email, &password, &device)?;
            crate::keychain::set(&server, &token)?;
            *a.token.lock().unwrap() = Some(token);
            a.view.lock().unwrap().signed_in = true;
            // Signed in even if this first load fails; reopening Settings tries again.
            if let Err(e) = a.load() {
                return Err(Refused::Other(format!("Signed in, but your account couldn't be loaded: {}", e.message())));
            }
            Ok(None)
        });
    }

    /// Reloads (Settings → Account opened); does nothing signed out or while busy.
    pub fn refresh(self: &Arc<Self>) {
        if self.view.lock().unwrap().signed_in {
            self.job(Job::Loading, |a| a.load().map(|_| None));
        }
    }

    pub fn sign_out(self: &Arc<Self>) {
        self.job(Job::SigningOut, |a| {
            let _ = a.client().logout();
            a.forget();
            Ok(None)
        });
    }

    pub fn change_password(self: &Arc<Self>, old: String, new: String, repeat: String) {
        self.job(Job::ChangingPassword, move |a| {
            if new != repeat {
                return Err("The new passwords don't match.".to_string().into());
            }
            a.client().change_password(&old, &new)?;
            a.load()?;
            Ok(Some("Password changed. Your other computers were signed out.".into()))
        });
    }

    pub fn remove_device(self: &Arc<Self>, id: String) {
        self.job(Job::RemovingDevice, move |a| {
            a.client().remove_device(&id)?;
            a.load()?;
            Ok(Some("Computer signed out.".into()))
        });
    }

    // ---------------------------------------------------------------- admins

    fn account(&self, id: &str) -> Option<AdminAccount> {
        self.view.lock().unwrap().accounts.iter().find(|u| u.user.id == id).cloned()
    }

    pub fn add_account(self: &Arc<Self>, name: String, email: String, password: String, admin: bool) {
        self.job(Job::AddingAccount, move |a| {
            let (user, made_up) = a.client().add_account(&name, &email, (!password.is_empty()).then_some(password.as_str()), admin)?;
            if let Some(p) = made_up {
                a.view.lock().unwrap().made_up = Some((user.email.clone(), p));
            }
            a.load()?;
            Ok(Some(format!("Added {}.", user.name)))
        });
    }

    pub fn reset_password(self: &Arc<Self>, id: String) {
        self.job(Job::ResettingPassword, move |a| {
            let who = a.account(&id).map(|u| u.user).unwrap_or_default();
            if let Some(p) = a.client().reset_password(&id)? {
                a.view.lock().unwrap().made_up = Some((who.email.clone(), p));
            }
            a.load()?;
            Ok(Some(format!("New password for {}. Their computers were signed out.", who.name)))
        });
    }

    pub fn change_account(self: &Arc<Self>, id: String, change: AccountChange) {
        self.job(Job::ChangingAccount, move |a| {
            let who = a.account(&id).map(|u| u.user.name).unwrap_or_else(|| "The account".into());
            a.client().change_account(&id, change)?;
            a.load()?;
            Ok(Some(match change {
                AccountChange::TurnOff => format!("{who} is turned off and signed out everywhere."),
                AccountChange::TurnOn => format!("{who} is turned on."),
                AccountChange::MakeAdmin => format!("{who} is now an admin."),
                AccountChange::RemoveAdmin => format!("{who} is no longer an admin."),
            }))
        });
    }

    /// The made-up password was passed on.
    pub fn clear_made_up(&self) {
        self.view.lock().unwrap().made_up = None;
        (self.changed)();
    }
}
