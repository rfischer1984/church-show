//! Settings → Account: the signed-in state and what the section shows. Network work goes
//! through `sync_client` on a background thread, one job at a time; library sync will use
//! `sync_client` directly, not this.

use crate::connection::{Connection, Round, Shown, TICK};
use crate::localserver::{self, Met, ServerKey};
use crate::sync_client::{AccountChange, AdminAccount, Client, Me, Refused};
use crate::syncserver::{Asked, ServerName, SyncServer, WebName};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

/// A server on the local network whose Server Code a person has to compare. Until they say it
/// matches, it's sent nothing about this computer or the account.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub met: Met,
    pub code: String,
}

/// Everything the Account section shows.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct View {
    /// None: no server.
    pub server: Option<ServerName>,
    /// How to show that server.
    pub shown: Shown,
    /// The Server Code to compare before going on.
    pub check: Option<Check>,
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
    pub connection: Connection,
    /// Keeps the server's name in this computer's settings (None: no server).
    save_server: Box<dyn Fn(Option<&ServerName>) + Send + Sync>,
    changed: Box<dyn Fn() + Send + Sync>,
}

impl Account {
    /// Starts signed out; a saved sign-in is read from the keychain in the background (the
    /// keychain may ask permission, which must not hold up the window).
    /// `earlier` is the server that builds before 0.86.0 filled in and didn't save: a computer still
    /// signed in to it keeps it.
    pub fn new(
        server: Option<String>,
        earlier: Option<ServerName>,
        device_name: String,
        connection: Connection,
        save_server: impl Fn(Option<&ServerName>) + Send + Sync + 'static,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Account> {
        let server = server.and_then(|s| ServerName::from_saved(&s));
        connection.use_server(server.as_ref());
        let a = Arc::new(Account {
            view: Mutex::new(View { server, ..Default::default() }),
            token: Mutex::new(None),
            device_name,
            connection,
            save_server: Box::new(save_server),
            changed: Box::new(changed),
        });
        let weak = Arc::downgrade(&a);
        let keep_up = move || {
            let mut round = Round::default();
            let mut asked = Asked::Now;
            loop {
                let Some(a) = weak.upgrade() else { return };
                if a.connection.keep_up(&mut round, asked, || a.staying_client()) {
                    (a.changed)();
                }
                let wake = a.connection.wake.clone();
                drop(a);
                asked = wake.wait(TICK);
            }
        };
        if let Err(e) = std::thread::Builder::new().name("server connection".into()).spawn(keep_up) {
            eprintln!("warning: the server's local address isn't looked for: {e}");
        }
        a.job(Job::Loading, |a| {
            let saved = a.view.lock().unwrap().server.clone();
            let server = match saved {
                Some(server) => server,
                None => {
                    let signed_in = |s: &ServerName| crate::keychain::get(s).is_some();
                    let Some(kept) = earlier.and_then(|s| ServerName::from_saved(&s.saved())).filter(signed_in) else { return Ok(None) };
                    a.use_server(Some(&kept));
                    kept
                }
            };
            let Some(token) = crate::keychain::get(&server) else { return Ok(None) };
            a.signed_in(token);
            a.load().map(|_| None)
        });
        a
    }

    pub fn view(&self) -> View {
        let mut v = self.view.lock().unwrap().clone();
        v.shown = v.server.as_ref().map(|s| self.connection.shown(s)).unwrap_or_default();
        v
    }

    /// Requests with this computer's sign-in (None when signed out), for library sync.
    pub fn signed_in_client(&self) -> Option<Client> {
        let token = self.token.lock().unwrap().clone()?;
        Some(Client::new(self.connection.server()?, Some(token)))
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
        self.signed_in_client().filter(|c| Some(c.name()) == server.as_ref())
    }

    pub fn device_name(&self) -> String {
        self.device_name.clone()
    }

    fn client(&self) -> Result<Client, Refused> {
        self.signed_in_client().ok_or_else(|| Refused::Other("Sign in first.".into()))
    }

    /// For requests with a password in them.
    fn client_at_root(&self) -> Result<Client, Refused> {
        let token = self.token.lock().unwrap().clone().ok_or_else(|| Refused::Other("Sign in first.".into()))?;
        Ok(Client::new(self.connection.at_root()?, Some(token)))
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
        if let Some(server) = server {
            crate::keychain::delete(&server);
        }
    }

    /// Reloads this account (and everyone's, for admins).
    fn load(&self) -> Result<(), Refused> {
        let c = self.client()?;
        let me = c.me()?;
        let accounts = if me.user.admin { c.accounts()? } else { Vec::new() };
        let mut v = self.view.lock().unwrap();
        v.me = me;
        v.accounts = accounts;
        Ok(())
    }

    /// Keeps the sign-in. The ways to the server are looked at again, now that they can be asked whether they
    /// take it.
    fn signed_in(&self, token: String) {
        *self.token.lock().unwrap() = Some(token);
        // At once, so nothing uses the sign-in on a way that wasn't asked.
        let mut v = self.view.lock().unwrap();
        v.signed_in = true;
        if let Some(server) = self.connection.server() {
            server.route().look_again();
        }
    }

    fn use_server(&self, server: Option<&ServerName>) {
        self.view.lock().unwrap().server = server.cloned();
        self.connection.use_server(server);
        (self.save_server)(server);
    }

    /// Takes a server's address as typed once a sync server answers there.
    pub fn connect(self: &Arc<Self>, typed: String) {
        if let Some(at) = localserver::typed(&typed) {
            return self.connect_locally(at, None);
        }
        self.job(Job::Connecting, move |a| {
            let server = WebName::typed(&typed)?;
            if a.view.lock().unwrap().signed_in {
                return Err("This computer is signed in. Type the server's address on your network, like 192.168.1.20. To use another server, sign out first.".to_string().into());
            }
            Client::new(SyncServer::at_web(server.clone()), None).hello()?;
            a.use_server(Some(&ServerName::Web(server)));
            Ok(None)
        });
    }

    /// Connects to a server from the list of those on this network, by its key.
    pub fn connect_nearby(self: &Arc<Self>, key: ServerKey) {
        if let Some(met) = self.connection.nearby.servers().into_iter().find(|m| m.key == key) {
            self.connect_locally(met.at, Some(key));
        }
    }

    /// Meets the server at this address on the local network. One that a person confirmed before is used at
    /// once. For any other, they compare the Server Code first. While signed in, the address is only taken for
    /// the server in use, if its key answers.
    fn connect_locally(self: &Arc<Self>, at: SocketAddr, picked: Option<ServerKey>) {
        self.job(Job::Connecting, move |a| {
            a.may_meet(at)?;
            // A server with too many visitors can hang up on one that isn't signed in, so it's asked twice.
            let meet = || localserver::meet(at, Duration::from_secs(5));
            let met = meet().or_else(meet).ok_or_else(|| nobody_there(at))?;
            if picked.is_some_and(|key| key != met.key) {
                return Err(format!("Another server answers at {} now. Pick it from the list again.", localserver::shown(at)).into());
            }
            let used = {
                let v = a.view.lock().unwrap();
                v.server.clone().filter(|_| v.signed_in)
            };
            match used {
                Some(used) => a.connection.also_at(&used, &met)?,
                None if a.connection.is_confirmed(&met) => a.use_server(Some(&a.connection.confirmed(&met))),
                None => {
                    let code = met.key.code();
                    a.view.lock().unwrap().check = Some(Check { met, code });
                }
            }
            Ok(None)
        });
    }

    /// The first connection to a server on the local network can make a Mac ask for permission.
    fn may_meet(&self, at: SocketAddr) -> Result<(), Refused> {
        match self.connection.may_meet(at) {
            true => Ok(()),
            false => Err("Church Show is presenting, and a first connection on your network can make the computer ask for permission. Connect when you're done presenting.".to_string().into()),
        }
    }

    /// Looks for the best way to the server now, and asks it again where else it is (Sync Now).
    pub fn look_now(&self) {
        self.connection.wake.ask(Asked::Person);
    }

    /// A person says the Server Code matches: this server is used from now on.
    pub fn code_matches(self: &Arc<Self>) {
        self.job(Job::Connecting, |a| {
            let check = {
                let mut v = a.view.lock().unwrap();
                v.check.take().filter(|_| !v.signed_in)
            };
            if let Some(check) = check {
                a.use_server(Some(&a.connection.confirmed(&check.met)));
            }
            Ok(None)
        });
    }

    /// The Server Code doesn't match, or wasn't compared: nothing is kept.
    pub fn forget_check(&self) {
        self.view.lock().unwrap().check = None;
        (self.changed)();
    }

    /// Goes back to working without a server (signed out only). Added again, a server on the local network
    /// has its code compared again.
    pub fn remove_server(&self) {
        let used = {
            let v = self.view.lock().unwrap();
            if v.signed_in || v.busy.is_some() {
                return;
            }
            v.server.clone()
        };
        if let Some(used) = used {
            self.connection.forget(&used);
        }
        self.use_server(None);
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
            let server = a.connection.at_root()?;
            let token = Client::new(server.clone(), None).login(&email, &password, &device)?;
            crate::keychain::set(server.name(), &token)?;
            a.connection.new_sign_in(server.name());
            a.signed_in(token);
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
            let _ = a.client().and_then(|c| c.logout());
            a.forget();
            Ok(None)
        });
    }

    pub fn change_password(self: &Arc<Self>, old: String, new: String, repeat: String) {
        self.job(Job::ChangingPassword, move |a| {
            if new != repeat {
                return Err("The new passwords don't match.".to_string().into());
            }
            a.client_at_root()?.change_password(&old, &new)?;
            a.load()?;
            Ok(Some("Password changed. Your other computers were signed out.".into()))
        });
    }

    pub fn remove_device(self: &Arc<Self>, id: String) {
        self.job(Job::RemovingDevice, move |a| {
            a.client()?.remove_device(&id)?;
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
            let (user, made_up) = a.client_at_root()?.add_account(&name, &email, (!password.is_empty()).then_some(password.as_str()), admin)?;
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
            if let Some(p) = a.client_at_root()?.reset_password(&id)? {
                a.view.lock().unwrap().made_up = Some((who.email.clone(), p));
            }
            a.load()?;
            Ok(Some(format!("New password for {}. Their computers were signed out.", who.name)))
        });
    }

    pub fn change_account(self: &Arc<Self>, id: String, change: AccountChange) {
        self.job(Job::ChangingAccount, move |a| {
            let who = a.account(&id).map(|u| u.user.name).unwrap_or_else(|| "The account".into());
            a.client()?.change_account(&id, change)?;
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

fn nobody_there(at: SocketAddr) -> String {
    let at = localserver::shown(at);
    let mac = if cfg!(target_os = "macos") { " On this Mac, also check System Settings → Privacy & Security → Local Network." } else { "" };
    format!("Church Show found no sync server at {at}. Check the address, and that Local Connections are on in the server's settings.{mac}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connection::Via;
    use crate::standin::StandIn;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    /// A computer's settings folder, and what it saved as its server.
    struct Computer {
        dir: PathBuf,
        saved: Arc<Mutex<Option<String>>>,
        presenting: Arc<AtomicBool>,
    }

    impl Computer {
        fn new() -> Computer {
            let dir = std::env::temp_dir().join(format!("church-show-account-{}", churchshow::doc::new_id()));
            std::fs::create_dir(&dir).unwrap();
            Computer { dir, saved: Arc::default(), presenting: Arc::default() }
        }

        /// Church Show starts.
        fn start(&self) -> Arc<Account> {
            let saved = self.saved.clone();
            let connection = Connection::new(self.dir.join("servers.json"), Arc::default(), self.presenting.clone());
            let before = saved.lock().unwrap().clone();
            let a = Account::new(before, None, "Laptop".into(), connection, move |s| *saved.lock().unwrap() = s.map(|s| s.saved().to_string()), || {});
            idle(&a);
            a
        }
    }

    impl Drop for Computer {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(Path::new(&self.dir));
        }
    }

    fn idle(a: &Account) -> View {
        let start = Instant::now();
        while a.view().busy.is_some() {
            assert!(start.elapsed() < Duration::from_secs(60), "still {:?}", a.view().busy);
            std::thread::sleep(Duration::from_millis(5));
        }
        a.view()
    }

    fn connect(a: &Arc<Account>, address: impl ToString) -> View {
        a.connect(address.to_string());
        idle(a)
    }

    fn sign_in(a: &Arc<Account>) -> View {
        a.sign_in("me@example.org".into(), "password".into());
        idle(a)
    }

    #[test]
    fn the_code_is_compared_before_anything_is_sent() {
        let (computer, server) = (Computer::new(), StandIn::new());
        let a = computer.start();
        let v = connect(&a, server.local());
        let check = v.check.expect("a code to compare");
        assert_eq!((check.code, check.met.title.as_str()), (server.key.code(), "Grace Church"));
        assert_eq!((v.server, v.error), (None, None));
        // Not even by trying to sign in.
        assert_eq!(sign_in(&a).error.as_deref(), Some("Add your sync server first."));
        assert_eq!(server.seen(), ["local GET /v1/hello"]);

        a.forget_check();
        assert_eq!(a.view().check, None);
        assert!(!computer.dir.join("servers.json").exists(), "nothing is kept without a yes");

        connect(&a, server.local());
        a.code_matches();
        let v = idle(&a);
        assert_eq!((v.shown.title.as_str(), v.shown.address), ("Grace Church", server.local().to_string()));
        let v = sign_in(&a);
        assert!(v.signed_in, "{:?}", v.error);
        assert_eq!(server.count("web "), 0);
        let name = format!("local:{}-{}", server.id.as_str(), String::from(server.key));
        assert_eq!(computer.saved.lock().unwrap().as_deref(), Some(name.as_str()));
        assert!(WebName::typed(&name).is_err(), "0.90.7 reads this as no server");

        // The next start is still signed in, and signing in again needs no code.
        let a = computer.start();
        assert!(a.view().signed_in);
        a.sign_out();
        idle(&a);
        assert_eq!(connect(&a, server.local()).check, None);
        assert_eq!(a.view().server.unwrap().saved(), name);
        // Removed, it's asked again.
        a.remove_server();
        assert!(connect(&a, server.local()).check.is_some());
    }

    /// The server was set up again from a backup, or an impostor gives its ID: another key is another server.
    #[test]
    fn a_server_with_a_known_id_and_another_key_is_another_server() {
        let server = StandIn::new();
        let (computer, a) = signed_in_locally(&server);
        let name = a.view().server.unwrap();
        a.sign_out();
        idle(&a);
        let logins = server.count("/v1/login");
        let twin = server.rebuilt();
        assert_eq!(connect(&a, twin.local()).check.expect("a code to compare").code, twin.key.code());
        assert_eq!(twin.seen(), ["local GET /v1/hello"]);
        a.code_matches();
        let other = idle(&a).server.unwrap();
        assert_ne!(other, name);
        assert!(sign_in(&a).signed_in);
        assert_eq!(server.count("/v1/login"), logins);
        // Both keep their names after a restart, and neither needs its code again.
        drop(a);
        std::thread::sleep(TICK * 2);
        let a = computer.start();
        assert_eq!((a.view().signed_in, a.view().server), (true, Some(other)));
        a.sign_out();
        idle(&a);
        assert_eq!(connect(&a, server.local()).check, None);
        assert_eq!(a.view().server, Some(name));
    }

    /// Two churches can both have a server at 192.168.1.20.
    #[test]
    fn two_servers_at_one_address_are_never_mixed_up() {
        let (computer, first, second) = (Computer::new(), StandIn::new(), StandIn::new());
        first.about(|about| about["web_address"] = serde_json::Value::Null);
        let a = computer.start();
        connect(&a, first.local());
        a.code_matches();
        idle(&a);
        assert!(sign_in(&a).signed_in);
        let name = a.view().server.unwrap();

        // The laptop visits the other church.
        first.close_local();
        second.move_local_to(first.local());
        a.refresh();
        assert!(idle(&a).error.is_some());
        assert!(a.view().signed_in, "still signed in to the first");
        assert_eq!(second.seen().len(), second.count("GET /v1/hello"), "{:?}", second.seen());

        a.sign_out();
        idle(&a);
        a.remove_server();
        let check = connect(&a, second.local()).check.expect("a code to compare");
        assert_eq!(check.code, second.key.code());
        a.code_matches();
        assert_ne!(idle(&a).server.unwrap(), name);
        assert!(sign_in(&a).signed_in);
        assert_eq!(crate::keychain::get(&name), None, "signed out of the first");
    }

    #[test]
    fn an_address_without_a_server_says_what_to_check() {
        let (computer, server) = (Computer::new(), StandIn::new());
        server.close_local();
        let error = connect(&computer.start(), server.local()).error.unwrap();
        assert!(error.starts_with(&format!("Church Show found no sync server at {}. Check the address", server.local())), "{error}");
    }

    /// Waits until the server is reached this way.
    fn until(a: &Account, via: Via) -> View {
        let start = Instant::now();
        while a.view().shown.via != via {
            assert!(start.elapsed() < Duration::from_secs(60), "{:?}", a.view().shown);
            std::thread::sleep(Duration::from_millis(5));
        }
        a.view()
    }

    fn reload(a: &Arc<Account>) -> View {
        a.refresh();
        idle(a)
    }

    /// A computer that's signed in through the Web Address, as every one is before 0.91.0.
    fn signed_in_on_the_web(server: &StandIn) -> (Computer, Arc<Account>) {
        let computer = Computer::new();
        let a = computer.start();
        assert_eq!(connect(&a, server.web()).error, None);
        assert!(sign_in(&a).signed_in);
        (computer, a)
    }

    #[test]
    fn a_signed_in_computer_learns_the_local_address_and_switches_both_ways() {
        let server = StandIn::new();
        let (computer, a) = signed_in_on_the_web(&server);
        let v = until(&a, Via::Network);
        assert_eq!((v.check, v.shown.address, v.shown.title.as_str()), (None, server.local().to_string(), "Grace Church"));
        assert_eq!(v.server.as_ref().unwrap().saved(), server.web(), "saved state stays where it was");
        assert!(crate::keychain::get(v.server.as_ref().unwrap()).is_some());

        // Home: the next request can't connect, so the Web Address is used from then on.
        server.close_local();
        reload(&a);
        until(&a, Via::Internet);
        assert_eq!(reload(&a).error, None);
        // Back at church.
        server.open_local();
        a.look_now();
        until(&a, Via::Network);
        // At the next start, only the questions about the server itself go over the internet.
        drop(a);
        let synced = || server.seen().iter().filter(|s| s.starts_with("web ") && !s.contains("/v1/server") && !s.contains("/v1/proof")).count();
        let before = synced();
        let a = computer.start();
        assert!(a.view().signed_in);
        assert_eq!(a.view().shown.via, Via::Network);
        assert_eq!(synced(), before);
    }

    #[test]
    fn a_computer_away_from_the_server_looks_there_once_at_the_start() {
        let server = StandIn::new();
        let (computer, a) = signed_in_on_the_web(&server);
        until(&a, Via::Network);
        drop(a);
        // Something takes connections at the local address and never answers.
        server.close_local();
        let silent = std::net::TcpListener::bind(server.local()).unwrap();
        let tries: Arc<Mutex<Vec<Instant>>> = Arc::default();
        let noted = tries.clone();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for connection in silent.incoming().take(2) {
                noted.lock().unwrap().push(Instant::now());
                held.push(connection);
            }
        });
        let a = computer.start();
        assert_eq!((a.view().signed_in, a.view().shown.via), (true, Via::Internet));
        eventually("a later look", || tries.lock().unwrap().len() > 1);
        let tries = tries.lock().unwrap();
        // A look takes 2 seconds. The next one is the usual one, a second after it here.
        assert!(tries[1] - tries[0] > Duration::from_millis(2900), "{:?}", tries[1] - tries[0]);
    }

    /// Signed in on the local network, by comparing the code.
    fn signed_in_locally(server: &StandIn) -> (Computer, Arc<Account>) {
        let computer = Computer::new();
        let a = computer.start();
        connect(&a, server.local());
        a.code_matches();
        idle(&a);
        assert!(sign_in(&a).signed_in);
        (computer, a)
    }

    /// Waits until this is so.
    fn eventually(what: &str, so: impl Fn() -> bool) {
        let start = Instant::now();
        while !so() {
            assert!(start.elapsed() < Duration::from_secs(60), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn kept(computer: &Computer) -> String {
        std::fs::read_to_string(computer.dir.join("servers.json")).unwrap()
    }

    #[test]
    fn a_server_first_met_on_the_network_is_found_at_the_web_address_it_proves() {
        let server = StandIn::new();
        let (computer, a) = signed_in_locally(&server);
        let name = a.view().server;
        eventually("its Web Address", || kept(&computer).contains(&server.web()));
        // The password never goes there, only to the key that was confirmed.
        server.close_local();
        a.look_now();
        until(&a, Via::Internet);
        assert_eq!(reload(&a).error, None);
        assert_eq!(a.view().server, name);
        a.change_password("old".into(), "new".into(), "new".into());
        assert!(idle(&a).error.unwrap().contains("go to it only there"));
        a.sign_out();
        idle(&a);
        assert!(sign_in(&a).error.unwrap().contains("go to it only there"));
        assert_eq!(server.count("web POST /v1/login") + server.count("web POST /v1/password"), 0);
        server.open_local();
        assert!(sign_in(&a).signed_in);
        server.close_local();
        a.look_now();
        until(&a, Via::Internet);
        // The admin clears the Web Address: it's forgotten.
        server.about(|about| about["web_address"] = serde_json::Value::Null);
        until(&a, Via::Nothing);
        server.open_local();
        a.look_now();
        until(&a, Via::Network);
        eventually("no Web Address", || !kept(&computer).contains(&server.web()));
    }

    /// A Web Address on the server's card that isn't the server's (any more): another server is there, or one
    /// that's too busy to prove anything. It gets nothing, and its refusal signs nobody out.
    #[test]
    fn a_web_address_without_a_proof_gets_nothing_and_signs_nobody_out() {
        // The attack: the address worked and was proved, then somebody else has it.
        for (proved_before, busy) in [(false, false), (false, true), (true, false), (true, true)] {
            let (server, other) = (StandIn::new(), StandIn::new());
            other.busy_proofs(busy);
            if !proved_before {
                let web = other.web();
                server.about(|about| about["web_address"] = web.as_str().into());
            }
            let (computer, a) = signed_in_locally(&server);
            let web = if proved_before { server.web() } else { other.web() };
            eventually("the address", || kept(&computer).contains(&web));
            server.close_local();
            a.look_now();
            if proved_before {
                until(&a, Via::Internet);
                server.close_web();
                other.move_web_to(&server);
                a.look_now();
            }
            eventually("a look at it", || other.count("/v1/proof") > 0);
            until(&a, Via::Nothing);
            reload(&a);
            a.look_now();
            reload(&a);
            assert!(a.view().signed_in);
            let private: Vec<_> = other.seen_with("authorization");
            // A request can still be on its way when the address changes hands. From the first look on, nothing goes there.
            assert!(private.len() <= if proved_before { 1 } else { 0 }, "{private:?}");
            server.open_local();
            a.look_now();
            until(&a, Via::Network);
            assert_eq!(reload(&a).error, None);
        }
    }

    /// B says it has A's ID, key, addresses and name, when a person signs in to it or later. A code of A's that a
    /// person compares while signed in to B does nothing for B.
    #[test]
    fn a_server_that_says_its_another_one_gets_nothing_of_the_other() {
        for later in [false, true] {
            let a = StandIn::new();
            let b = StandIn::with_id_of(&a);
            b.passes_on_to(&a);
            let lie = |about: &mut serde_json::Value| {
                about["key"] = String::from(a.key).into();
                about["local_addresses"] = serde_json::json!([a.local().to_string()]);
            };
            if !later {
                b.about(lie);
            }
            let (computer, acct) = signed_in_locally(&a);
            let name = acct.view().server.unwrap();
            acct.sign_out();
            idle(&acct);
            let at_a = a.seen_with("authorization").len();

            assert_eq!(connect(&acct, b.web()).error, None);
            assert!(sign_in(&acct).signed_in);
            if later {
                b.about(lie);
            }
            let asked = b.count("/v1/server");
            eventually("B's word taken in", || b.count("/v1/server") > asked + 1);
            assert_eq!(acct.view().server.unwrap().saved(), b.web(), "B is only B");
            // A is near and announced, and the person tries its address.
            announce(&acct, &a);
            acct.look_now();
            let v = connect(&acct, a.local());
            assert!(v.check.is_none() && v.error.is_some());
            acct.code_matches();
            idle(&acct);
            assert_eq!(acct.view().shown.via, Via::Internet);
            assert_eq!((a.seen_with("authorization").len(), a.count("/v1/login")), (at_a, 1));
            assert!(!web_entries(&computer).contains(&String::from(a.key)), "A's key isn't B's");
            acct.sign_out();
            idle(&acct);

            // Back to A: B gets nothing more, also when A is away.
            assert_eq!(connect(&acct, a.local()).check, None);
            assert_eq!(acct.view().server, Some(name));
            let at_b = b.seen().len();
            assert!(sign_in(&acct).signed_in);
            a.close_local();
            a.close_web();
            reload(&acct);
            acct.look_now();
            reload(&acct);
            std::thread::sleep(TICK * 10);
            assert_eq!(b.seen()[at_b..], [] as [String; 0]);
        }
    }

    /// The web entries as they're saved.
    fn web_entries(computer: &Computer) -> String {
        serde_json::from_str::<serde_json::Value>(&kept(computer)).unwrap()["web"].to_string()
    }

    /// B says that its Web Address is one that a person later types for A.
    #[test]
    fn a_typed_web_address_goes_to_the_server_there_whoever_claimed_it() {
        let (a, b) = (StandIn::new(), StandIn::new());
        let (claimed, key) = (a.web(), String::from(b.key));
        b.about(|about| about["web_address"] = claimed.as_str().into());
        let (computer, acct) = signed_in_locally(&b);
        eventually("the claim", || kept(&computer).contains(&claimed) && kept(&computer).contains(&key));
        assert!(acct.connection.at(&claimed).is_none(), "app updates from there don't go to B");
        acct.sign_out();
        idle(&acct);
        let at_b = b.seen_with("authorization").len();
        let logins = b.count("/v1/login");
        assert_eq!(connect(&acct, &claimed).error, None);
        assert!(sign_in(&acct).signed_in);
        assert_eq!(acct.view().server.unwrap().saved(), claimed);
        // A look at B that had begun can still say hello. Nothing about the account goes there.
        assert_eq!((a.count("web POST /v1/login"), b.count("/v1/login"), b.seen_with("authorization").len()), (1, logins, at_b));
    }

    /// The server moved to a new Web Address, with its key or from a backup, and the old one still runs. The
    /// address a person types gets the password, whatever this computer knew.
    #[test]
    fn a_typed_address_always_gets_the_password() {
        for same_key in [true, false] {
            let old = StandIn::new();
            let new = if same_key { StandIn::with_key_of(&old) } else { old.rebuilt() };
            new.close_local();
            let (computer, a) = signed_in_locally(&old);
            a.sign_out();
            idle(&a);
            connect(&a, old.web());
            assert!(sign_in(&a).signed_in);
            until(&a, Via::Network);
            a.sign_out();
            idle(&a);
            let before = (old.count("/v1/login"), old.count("/v1/me"));

            assert_eq!(connect(&a, new.web()).error, None);
            announce(&a, &old);
            assert!(sign_in(&a).signed_in);
            assert_eq!(a.view().server.unwrap().saved(), new.web());
            let asked = new.count("/v1/server");
            eventually("some looks", || new.count("/v1/server") > asked + 1);
            assert_eq!(reload(&a).error, None);
            assert_eq!(a.view().shown.via, Via::Internet);
            assert_eq!((old.count("/v1/login"), old.count("/v1/me"), new.count("web POST /v1/login")), (before.0, before.1, 1));
            assert!(!a.view().shown.changed, "it isn't about this server");
            // Every one of them is an entry of its own.
            let kept: serde_json::Value = serde_json::from_str(&kept(&computer)).unwrap();
            assert_eq!((kept["web"].as_array().unwrap().len(), kept["local"].as_array().unwrap().len()), (2, 1));
        }
    }

    /// A server that's too busy to prove its address stays the server it is, without a local way until it can.
    #[test]
    fn a_busy_proof_changes_nothing_but_the_way() {
        let server = StandIn::new();
        server.busy_proofs(true);
        let (computer, a) = signed_in_on_the_web(&server);
        let asked = server.count("/v1/proof");
        eventually("a busy answer", || server.count("/v1/proof") > asked);
        a.sign_out();
        idle(&a);
        connect(&a, server.web());
        assert!(sign_in(&a).signed_in);
        assert_eq!((a.view().server.unwrap().saved(), a.view().shown.via), (server.web(), Via::Internet));
        assert_eq!(server.count("local "), 0);
        let kept: serde_json::Value = serde_json::from_str(&kept(&computer)).unwrap();
        assert_eq!((kept["web"].as_array().unwrap().len(), kept["local"].as_array().unwrap().len()), (1, 0));
        server.busy_proofs(false);
        a.sign_out();
        idle(&a);
        assert!(sign_in(&a).signed_in);
        until(&a, Via::Network);
    }

    /// What a busy server proved before still counts. Only a clear no takes the local way away.
    #[test]
    fn a_busy_server_keeps_its_local_way() {
        let server = StandIn::new();
        let (computer, a) = signed_in_on_the_web(&server);
        until(&a, Via::Network);
        server.busy_proofs(true);
        let asked = server.count("/v1/proof");
        eventually("busy answers", || server.count("/v1/proof") > asked + 1);
        a.look_now();
        std::thread::sleep(TICK * 5);
        assert_eq!(a.view().shown.via, Via::Network);
        assert!(kept(&computer).contains(&String::from(server.key)));
        // A clear no: the admin took the address off the card.
        server.busy_proofs(false);
        server.about(|about| about["web_address"] = serde_json::Value::Null);
        a.look_now();
        until(&a, Via::Internet);
        assert!(!kept(&computer).contains(&String::from(server.key)));
        // It was used in this run, so going back to it isn't a first connection, also while presenting.
        computer.presenting.store(true, Ordering::Relaxed);
        server.about(|_| {});
        a.look_now();
        until(&a, Via::Network);
        // No Local Connections, or a server from before them, is a clear no too.
        server.about(|about| about["key"] = serde_json::Value::Null);
        a.look_now();
        until(&a, Via::Internet);
        server.about(|_| {});
        a.look_now();
        until(&a, Via::Network);
        server.older();
        a.look_now();
        until(&a, Via::Internet);
    }

    /// Without the Web Address on its card, the server can't prove anything. The admin has to save it.
    #[test]
    fn a_missing_web_address_on_the_card_is_what_the_person_hears_about() {
        let server = StandIn::new();
        server.about(|about| about["web_address"] = serde_json::Value::Null);
        let (_computer, a) = signed_in_on_the_web(&server);
        eventually("the reason in Settings", || a.view().shown.to_save == Some(server.web()));
        let error = connect(&a, server.local()).error.unwrap();
        assert!(error.contains(&format!("save this Web Address there: {}", server.web())) && error.contains("You stay signed in"), "{error}");
        assert!(connect(&a, StandIn::new().local()).error.unwrap().contains("isn't the one this computer is signed in to"));
        server.about(|_| {});
        a.look_now();
        until(&a, Via::Network);
        assert_eq!(a.view().shown.to_save, None);
    }

    /// Away from church, the server's Web Address refuses the sign-in. That isn't signing out, but the person
    /// hears what it may be.
    #[test]
    fn a_sign_in_that_ended_is_named_away_from_the_server() {
        let server = StandIn::new();
        let (computer, a) = signed_in_locally(&server);
        eventually("its Web Address", || kept(&computer).contains(&server.web()));
        server.close_local();
        a.look_now();
        until(&a, Via::Internet);
        server.end_sign_in();
        a.look_now();
        until(&a, Via::Nothing);
        let v = reload(&a);
        assert!(v.signed_in && v.error.clone().unwrap().contains("sign-in to the sync server may have ended"), "{:?}", v.error);
        // On its network, the server itself says so.
        server.open_local();
        a.look_now();
        eventually("signed out", || !reload(&a).signed_in);
    }

    #[test]
    fn sync_now_asks_an_older_server_again() {
        let server = StandIn::new();
        server.older();
        let (_computer, a) = signed_in_on_the_web(&server);
        std::thread::sleep(TICK * 10);
        // The server was updated.
        server.about(|_| {});
        a.look_now();
        until(&a, Via::Network);
    }

    /// While the computer slept, the Web Address went to somebody else. The first request waits for a proof.
    #[test]
    fn the_first_request_after_waking_waits_for_a_new_proof() {
        for on in [true, false] {
            let (server, other) = (StandIn::new(), StandIn::new());
            let (computer, a) = signed_in_locally(&server);
            eventually("its Web Address", || kept(&computer).contains(&server.web()));
            server.close_local();
            a.look_now();
            until(&a, Via::Internet);
            let route = a.connection.server().unwrap().route().clone();
            let proofs = server.count("/v1/proof");
            route.clock_moved(on);
            assert_eq!(reload(&a).error, None);
            assert!(server.count("/v1/proof") > proofs);

            other.busy_proofs(true);
            server.close_web();
            route.clock_moved(on);
            other.move_web_to(&server);
            assert!(reload(&a).error.is_some());
            assert_eq!(other.seen_with("authorization"), [] as [String; 0]);
            assert!(a.view().signed_in);
        }
    }

    #[test]
    fn a_lost_file_says_how_to_go_on() {
        let server = StandIn::new();
        let (computer, a) = signed_in_locally(&server);
        drop(a);
        std::thread::sleep(TICK * 2);
        std::fs::remove_file(computer.dir.join("servers.json")).unwrap();
        let a = computer.start();
        assert!(a.view().signed_in);
        assert!(reload(&a).error.unwrap().contains("remove the server and add it again"));
        a.sign_out();
        idle(&a);
        assert!(sign_in(&a).error.unwrap().contains("remove the server and add it again"));
        a.remove_server();
        assert!(connect(&a, server.local()).check.is_some());
        a.code_matches();
        idle(&a);
        assert!(sign_in(&a).signed_in);
    }

    /// The server behind a typed Web Address was rebuilt: it proves its new key for the same address.
    #[test]
    fn a_new_key_proved_at_the_typed_address_replaces_the_old_one() {
        let server = StandIn::new();
        let (_computer, a) = signed_in_on_the_web(&server);
        until(&a, Via::Network);
        let name = a.view().server;
        let rebuilt = server.rebuilt();
        server.close_local();
        server.close_web();
        rebuilt.move_web_to(&server);
        rebuilt.about(|_| {});
        a.look_now();
        eventually("the new key", || rebuilt.count("local GET /v1/server") > 0 && a.view().shown.via == Via::Network);
        assert_eq!((a.view().server, reload(&a).error), (name, None));
    }

    /// The same key at a server with other accounts (its whole folder was copied): it refuses this computer's
    /// sign-in, and that isn't signing out.
    #[test]
    fn a_refusal_somewhere_else_signs_nobody_out() {
        let server = StandIn::new();
        let copy = StandIn::with_key_of(&server);
        server.close_local();
        let (computer, a) = signed_in_on_the_web(&server);
        eventually("the key", || kept(&computer).contains(&String::from(server.key)));
        announce(&a, &copy);
        a.look_now();
        eventually("a look", || copy.count("local GET /v1/server") > 0);
        assert_eq!(reload(&a).error, None);
        assert_eq!((a.view().signed_in, a.view().shown.via), (true, Via::Internet));
        // The same when the copy takes the address over that's in use.
        server.open_local();
        a.look_now();
        until(&a, Via::Network);
        server.close_local();
        copy.move_local_to(server.local());
        for _ in 0..3 {
            reload(&a);
            assert!(a.view().signed_in);
        }
        until(&a, Via::Internet);
        // A refusal by the server itself is one.
        server.close_web();
        let other = StandIn::with_id_of(&server);
        other.move_web_to(&server);
        reload(&a);
        assert!(!a.view().signed_in);
    }

    fn announce(a: &Account, server: &StandIn) {
        let hello = serde_json::json!({ "app": "ChurchShowSync", "v": 1, "id": server.id, "name": "Grace Church", "port": server.local().port() });
        assert!(a.connection.nearby.packet(hello.to_string().as_bytes(), "127.0.0.1:5000".parse().unwrap()));
    }

    #[test]
    fn a_new_local_address_is_learned_from_the_server() {
        let server = StandIn::new();
        let (_computer, a) = signed_in_on_the_web(&server);
        until(&a, Via::Network);
        // Nobody announces the new address: the server says it over the internet.
        server.move_local_to("127.0.0.1:0".parse().unwrap());
        server.about(|_| {});
        a.look_now();
        eventually("the new address", || a.view().shown.address == server.local().to_string());
        assert_eq!(a.view().shown.via, Via::Network);
    }

    #[test]
    fn a_signed_in_computer_takes_only_the_same_server_at_a_typed_address() {
        let server = StandIn::new();
        let (_computer, a) = signed_in_locally(&server);
        server.close_web();
        // The server moved, and in Docker it can't announce that.
        server.move_local_to("127.0.0.1:0".parse().unwrap());
        let v = connect(&a, server.local());
        assert_eq!((v.check, v.error), (None, None));
        eventually("the new address", || a.view().shown.address == server.local().to_string());
        assert_eq!((until(&a, Via::Network).check, reload(&a).error), (None, None));

        let other = StandIn::new();
        let error = connect(&a, other.local()).error.unwrap();
        assert!(error.contains("isn't the one this computer is signed in to"), "{error}");
        assert_eq!(other.seen(), ["local GET /v1/hello"]);
        assert!(connect(&a, other.web()).error.unwrap().contains("sign out first"));

        // Set up again, it's another server: nothing here can give this one its key.
        let rebuilt = server.rebuilt();
        server.close_local();
        let v = connect(&a, rebuilt.local());
        assert!(v.check.is_none() && v.error.unwrap().contains("it was set up again"));
        assert_eq!(rebuilt.seen().len(), rebuilt.count("/v1/hello"));
    }

    /// The first connection on the local network can make a Mac ask for permission.
    #[test]
    fn no_first_local_connection_while_presenting() {
        let server = StandIn::new();
        let computer = Computer::new();
        computer.presenting.store(true, Ordering::Relaxed);
        let a = computer.start();
        connect(&a, server.web());
        assert!(sign_in(&a).signed_in);
        announce(&a, &server);
        eventually("the key", || kept(&computer).contains(&String::from(server.key)));
        a.look_now();
        std::thread::sleep(TICK * 10);
        assert_eq!((server.count("local "), a.view().shown.via), (0, Via::Internet));
        assert!(connect(&a, StandIn::new().local()).error.unwrap().contains("is presenting"));
        computer.presenting.store(false, Ordering::Relaxed);
        until(&a, Via::Network);
        // One that's been used goes on.
        computer.presenting.store(true, Ordering::Relaxed);
        server.close_local();
        a.look_now();
        until(&a, Via::Internet);
        server.open_local();
        a.look_now();
        until(&a, Via::Network);
    }

    #[test]
    fn one_slow_answer_doesnt_take_the_server_away() {
        let server = Arc::new(StandIn::new());
        server.about(|about| about["web_address"] = serde_json::Value::Null);
        let (_computer, a) = signed_in_locally(&server);
        until(&a, Via::Network);
        let slow = Arc::new(AtomicBool::new(true));
        let still = slow.clone();
        server.on_request(move |what| {
            if what.ends_with("/v1/hello") && still.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(4));
            }
        });
        a.look_now();
        eventually("a look without an answer", || a.view().shown.via == Via::Nothing);
        for _ in 0..5 {
            assert_eq!(reload(&a).error, None, "requests go on");
        }
        slow.store(false, Ordering::Relaxed);
        a.look_now();
        until(&a, Via::Network);
        // Another server at its address is something else.
        let other = StandIn::new();
        server.close_local();
        other.move_local_to(server.local());
        a.look_now();
        eventually("a look at the other", || other.count("/v1/hello") > 0);
        assert!(reload(&a).error.is_some());
        assert_eq!(other.seen().len(), other.count("/v1/hello"));
    }

    #[test]
    fn without_a_web_address_the_computer_waits_for_the_server() {
        let server = StandIn::new();
        server.about(|about| about["web_address"] = serde_json::Value::Null);
        let (_computer, a) = signed_in_locally(&server);
        server.close_local();
        reload(&a);
        until(&a, Via::Nothing);
        let v = reload(&a);
        assert!(v.signed_in && v.error.unwrap().contains("Your work is safe on this computer"));
        // The server comes back at another address: its announcement says where.
        server.move_local_to("127.0.0.1:0".parse().unwrap());
        announce(&a, &server);
        assert_eq!(until(&a, Via::Network).shown.address, server.local().to_string());
        assert_eq!(reload(&a).error, None);
    }

    /// The same server added both ways is two entries, each with its own saved state.
    #[test]
    fn the_same_server_added_both_ways_is_two() {
        let server = StandIn::new();
        let (_computer, a) = signed_in_on_the_web(&server);
        until(&a, Via::Network);
        let web = a.view().server;
        a.sign_out();
        idle(&a);
        assert!(connect(&a, server.local()).check.is_some(), "a person hasn't confirmed its code");
        a.code_matches();
        assert_ne!(idle(&a).server, web);
        assert!(sign_in(&a).signed_in);
        assert_eq!((server.count("web POST /v1/login"), server.count("local POST /v1/login")), (1, 1), "each to its own root");
        a.sign_out();
        idle(&a);
        connect(&a, server.web());
        assert_eq!(a.view().server, web);
        assert!(sign_in(&a).signed_in);
        assert_eq!((server.count("web POST /v1/login"), server.count("local POST /v1/login")), (2, 1));
    }

    #[test]
    fn an_older_server_is_used_as_before() {
        let server = StandIn::new();
        server.older();
        let (_computer, a) = signed_in_on_the_web(&server);
        assert_eq!(reload(&a).error, None);
        std::thread::sleep(TICK * 10);
        assert_eq!(a.view().shown, Shown { title: server.web(), address: server.web(), via: Via::Internet, changed: false, to_save: None });
        assert_eq!(server.count("local "), 0);
        assert!(server.count("/v1/server") <= 2, "at the sign-in, and once after it: {:?}", server.seen());
    }

    /// The server a person confirmed has another key now. Church Show says so, and only adding it again helps.
    #[test]
    fn another_key_stops_a_confirmed_server() {
        let server = StandIn::new();
        let (_computer, a) = signed_in_locally(&server);
        let name = a.view().server;
        let rebuilt = server.rebuilt();
        rebuilt.about(|_| {});
        server.close_local();
        rebuilt.move_local_to(server.local());
        a.look_now();
        eventually("the note", || a.view().shown.changed);
        // It still works through the Web Address it proved, and says so only in Settings.
        until(&a, Via::Internet);
        assert!(!a.view().shown.stopped());
        assert_eq!(reload(&a).error, None);
        server.close_web();
        a.look_now();
        until(&a, Via::Nothing);
        assert!(a.view().shown.stopped());
        assert!(reload(&a).error.unwrap().contains("another key"));
        assert_eq!(rebuilt.seen().len(), rebuilt.count("GET /v1/hello"), "{:?}", rebuilt.seen());

        a.sign_out();
        idle(&a);
        a.remove_server();
        assert_eq!(connect(&a, rebuilt.local()).check.unwrap().code, rebuilt.key.code());
        a.code_matches();
        assert_ne!(idle(&a).server, name);
        assert!(sign_in(&a).signed_in);
    }

    #[test]
    fn another_churchs_server_at_the_same_address_is_ignored() {
        let (server, other) = (StandIn::new(), StandIn::new());
        let (_computer, a) = signed_in_on_the_web(&server);
        until(&a, Via::Network);
        server.close_local();
        other.move_local_to(server.local());
        reload(&a);
        let v = until(&a, Via::Internet);
        assert!(!v.shown.changed, "it isn't this server, so there's nothing to warn about");
        assert_eq!(other.seen().len(), other.count("GET /v1/hello"));
    }

    #[test]
    fn a_server_that_isnt_right_is_not_asked_again_and_again() {
        let server = StandIn::new();
        let (_computer, a) = signed_in_locally(&server);
        until(&a, Via::Network);
        let rebuilt = server.rebuilt();
        server.close_local();
        rebuilt.move_local_to(server.local());
        server.close_web();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            a.connection.wake.ask(Asked::Soon);
            std::thread::sleep(Duration::from_millis(2));
        }
        // After 50 ms, then twice as long each time.
        assert!((1..=12).contains(&rebuilt.seen().len()), "{}", rebuilt.seen().len());
    }

    /// A request that's running stays on its way, and the next one takes the new way.
    #[test]
    fn an_upload_that_changes_ways_sends_the_file_once() {
        let file = std::env::temp_dir().join(format!("church-show-upload-{}", churchshow::doc::new_id()));
        std::fs::write(&file, "hello").unwrap();
        for (when, put) in [("local HEAD", "web PUT"), ("local PUT", "local PUT")] {
            let server = Arc::new(StandIn::new());
            let (_computer, a) = signed_in_on_the_web(&server);
            until(&a, Via::Network);
            let (s, acct) = (Arc::downgrade(&server), a.clone());
            server.on_request(move |what| {
                if what.starts_with(when) {
                    s.upgrade().unwrap().close_local();
                    acct.look_now();
                    until(&acct, Via::Internet);
                }
            });
            let client = a.staying_client().unwrap();
            client.upload(&file, "abc", 5, Arc::new(|_| {})).unwrap();
            assert_eq!(server.seen().iter().filter(|s| s.contains(" PUT ")).collect::<Vec<_>>(), [&format!("{put} /v1/blobs/abc")]);
            let got = file.with_extension("got");
            assert!(client.download("abc", &got, 10, &|_, _| {}).is_err(), "it arrived whole, but \"abc\" isn't its real SHA-256");
            assert_eq!((server.count("web GET /v1/blobs/abc"), server.count("local GET /v1/blobs/abc")), (1, 0));
        }
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn app_updates_come_the_same_way() {
        let server = StandIn::new();
        let (_computer, a) = signed_in_on_the_web(&server);
        until(&a, Via::Network);
        let updates = a.connection.at(&format!("{}/", server.web())).expect("the server in use");
        let _ = updates.update_request(reqwest::Method::GET, "/v1/updates/churchshow/x", Duration::from_secs(5)).unwrap().send();
        assert_eq!(server.count("local GET /v1/updates/"), 1);
        assert!(a.connection.at("https://updates.example.org").is_none(), "another server's updates come from there");
    }
}
