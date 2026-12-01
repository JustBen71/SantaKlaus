#[macro_use]
extern crate rocket;

use rand::seq::SliceRandom;
use rand::Rng;
use rocket::fs::{FileServer, NamedFile};
use rocket::http::Status;
use rocket::request::{FromRequest, Outcome, Request};
use rocket::serde::json::{serde_json, serde_json::json, Json, Value};
use rocket::State;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

const DB: &str = "data.json";

#[derive(Serialize, Deserialize)]
struct User {
    id: u32,
    name: String,
    pin: String,
    ideas: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Group {
    id: u32,
    name: String,
    budget: u32,
    members: Vec<u32>,
    exclusions: Vec<(u32, u32)>,
    draw: Option<Vec<(u32, u32)>>, // (offre, reçoit)
}

#[derive(Serialize, Deserialize, Default)]
struct Data {
    next_id: u32,
    users: Vec<User>,
    groups: Vec<Group>,
}

impl Data {
    fn load() -> Data {
        match std::fs::read_to_string(DB) {
            // panique plutôt que d'écraser un fichier corrompu au prochain save
            Ok(s) => serde_json::from_str(&s).expect("data.json illisible"),
            Err(_) => Data::default(),
        }
    }
    fn save(&self) -> Result<(), Status> {
        let tmp = format!("{DB}.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap())
            .and_then(|_| std::fs::rename(&tmp, DB))
            .map_err(|_| Status::InternalServerError)
    }
    fn new_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }
    fn group(&mut self, id: u32) -> Result<&mut Group, Status> {
        self.groups.iter_mut().find(|g| g.id == id).ok_or(Status::NotFound)
    }
}

type Db = Mutex<Data>;

struct Admin;

#[rocket::async_trait]
impl<'r> FromRequest<'r> for Admin {
    type Error = ();
    async fn from_request(req: &'r Request<'_>) -> Outcome<Self, ()> {
        let pw = std::env::var("ADMIN_PASSWORD").unwrap_or_default();
        match req.headers().get_one("X-Admin") {
            Some(h) if !pw.is_empty() && h == pw => Outcome::Success(Admin),
            _ => Outcome::Error((Status::Unauthorized, ())),
        }
    }
}

/// Tirage par backtracking sur un ordre aléatoire : trouve toujours une solution s'il en existe une.
fn draw(members: &[u32], excl: &[(u32, u32)], rng: &mut impl Rng) -> Option<Vec<(u32, u32)>> {
    fn solve(givers: &[u32], recv: &[u32], used: &mut [bool], out: &mut Vec<(u32, u32)>, excl: &[(u32, u32)]) -> bool {
        let Some(&g) = givers.get(out.len()) else { return true };
        for (j, &r) in recv.iter().enumerate() {
            if used[j] || g == r || excl.contains(&(g, r)) || excl.contains(&(r, g)) {
                continue;
            }
            used[j] = true;
            out.push((g, r));
            if solve(givers, recv, used, out, excl) {
                return true;
            }
            used[j] = false;
            out.pop();
        }
        false
    }
    if members.len() < 2 {
        return None;
    }
    let mut recv = members.to_vec();
    recv.shuffle(rng);
    let mut out = Vec::new();
    solve(members, &recv, &mut vec![false; recv.len()], &mut out, excl).then_some(out)
}

// ---------- admin ----------

#[get("/admin/state")]
fn state(_a: Admin, db: &State<Db>) -> Value {
    let d = db.lock().unwrap();
    // on n'envoie jamais le résultat du tirage, même à l'admin
    let groups: Vec<_> = d.groups.iter().map(|g| json!({
        "id": g.id, "name": g.name, "budget": g.budget,
        "members": g.members, "exclusions": g.exclusions, "drawn": g.draw.is_some(),
    })).collect();
    json!({ "users": d.users, "groups": groups })
}

#[derive(Deserialize)]
struct NewUser {
    name: String,
}

#[post("/admin/users", data = "<u>")]
fn add_user(_a: Admin, db: &State<Db>, u: Json<NewUser>) -> Result<(), Status> {
    let name = u.name.trim();
    if name.is_empty() {
        return Err(Status::BadRequest);
    }
    let mut d = db.lock().unwrap();
    let id = d.new_id();
    let pin = format!("{:04}", rand::thread_rng().gen_range(0..10000));
    d.users.push(User { id, name: name.into(), pin, ideas: vec![] });
    d.save()
}

#[delete("/admin/users/<id>")]
fn del_user(_a: Admin, db: &State<Db>, id: u32) -> Result<(), Status> {
    let mut d = db.lock().unwrap();
    d.users.retain(|u| u.id != id);
    for g in d.groups.iter_mut().filter(|g| g.members.contains(&id)) {
        g.members.retain(|&m| m != id);
        g.exclusions.retain(|&(a, b)| a != id && b != id);
        g.draw = None;
    }
    d.save()
}

#[derive(Deserialize)]
struct GroupIn {
    name: String,
    budget: u32,
    #[serde(default)]
    members: Vec<u32>,
    #[serde(default)]
    exclusions: Vec<(u32, u32)>,
}

#[post("/admin/groups", data = "<g>")]
fn add_group(_a: Admin, db: &State<Db>, g: Json<GroupIn>) -> Result<(), Status> {
    let mut d = db.lock().unwrap();
    let id = d.new_id();
    let g = g.into_inner();
    d.groups.push(Group { id, name: g.name, budget: g.budget, members: g.members, exclusions: g.exclusions, draw: None });
    d.save()
}

#[put("/admin/groups/<id>", data = "<input>")]
fn edit_group(_a: Admin, db: &State<Db>, id: u32, input: Json<GroupIn>) -> Result<(), Status> {
    let mut d = db.lock().unwrap();
    let i = input.into_inner();
    let g = d.group(id)?;
    if g.members != i.members || g.exclusions != i.exclusions {
        g.draw = None; // le tirage n'est plus valable
    }
    (g.name, g.budget, g.members, g.exclusions) = (i.name, i.budget, i.members, i.exclusions);
    d.save()
}

#[delete("/admin/groups/<id>")]
fn del_group(_a: Admin, db: &State<Db>, id: u32) -> Result<(), Status> {
    let mut d = db.lock().unwrap();
    d.groups.retain(|g| g.id != id);
    d.save()
}

#[post("/admin/groups/<id>/draw")]
fn run_draw(_a: Admin, db: &State<Db>, id: u32) -> Result<(), Status> {
    let mut d = db.lock().unwrap();
    let g = d.group(id)?;
    g.draw = Some(draw(&g.members, &g.exclusions, &mut rand::thread_rng()).ok_or(Status::Conflict)?);
    d.save()
}

// ---------- participants ----------

#[get("/users")]
fn users(db: &State<Db>) -> Value {
    let d = db.lock().unwrap();
    d.users.iter().map(|u| json!({ "id": u.id, "name": u.name })).collect()
}

#[derive(Deserialize)]
struct Login {
    id: u32,
    pin: String,
    ideas: Option<Vec<String>>,
}

// shortcut: PIN à 4 chiffres sans limite d'essais, ok entre amis ; ajouter un rate-limit si le site est public
#[post("/me", data = "<l>")]
fn me(db: &State<Db>, l: Json<Login>) -> Result<Value, Status> {
    let mut d = db.lock().unwrap();
    let u = d.users.iter_mut().find(|u| u.id == l.id && u.pin == l.pin).ok_or(Status::Unauthorized)?;
    if let Some(ideas) = &l.ideas {
        u.ideas = ideas.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    }
    let (uid, name, ideas) = (u.id, u.name.clone(), u.ideas.clone());
    if l.ideas.is_some() {
        d.save()?;
    }
    let groups: Vec<_> = d.groups.iter().filter(|g| g.members.contains(&uid)).map(|g| {
        let target = g.draw.as_ref()
            .and_then(|dr| dr.iter().find(|(a, _)| *a == uid))
            .and_then(|(_, b)| d.users.iter().find(|x| x.id == *b));
        json!({ "name": g.name, "budget": g.budget,
                "target": target.map(|t| json!({ "name": t.name, "ideas": t.ideas })) })
    }).collect();
    Ok(json!({ "name": name, "ideas": ideas, "groups": groups }))
}

// ---------- pages ----------

#[get("/admin")]
async fn admin_page() -> Option<NamedFile> {
    NamedFile::open("static/admin.html").await.ok()
}

#[get("/moi")]
async fn me_page() -> Option<NamedFile> {
    NamedFile::open("static/moi.html").await.ok()
}

#[launch]
fn rocket() -> _ {
    assert!(
        std::env::var("ADMIN_PASSWORD").is_ok_and(|p| !p.is_empty()),
        "Définis la variable d'environnement ADMIN_PASSWORD"
    );
    rocket::build()
        .manage(Mutex::new(Data::load()))
        .mount("/api", routes![state, add_user, del_user, add_group, edit_group, del_group, run_draw, users, me])
        .mount("/", routes![admin_page, me_page])
        .mount("/", FileServer::from("static"))
}

#[cfg(test)]
mod tests {
    use super::draw;

    #[test]
    fn draw_respects_rules() {
        let members = [1, 2, 3, 4, 5];
        let excl = [(1, 2), (3, 4)];
        for _ in 0..500 {
            let res = draw(&members, &excl, &mut rand::thread_rng()).unwrap();
            assert_eq!(res.len(), 5);
            let mut recv: Vec<_> = res.iter().map(|p| p.1).collect();
            recv.sort();
            assert_eq!(recv, members);
            for &(a, b) in &res {
                assert_ne!(a, b);
                assert!(!excl.contains(&(a, b)) && !excl.contains(&(b, a)));
            }
        }
    }

    #[test]
    fn draw_impossible() {
        assert!(draw(&[1, 2], &[(2, 1)], &mut rand::thread_rng()).is_none());
        assert!(draw(&[1], &[], &mut rand::thread_rng()).is_none());
    }
}
