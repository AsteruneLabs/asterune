use crate::instance::InstanceId;
use crate::session::{PlaceDescriptor, PlaceRequestMessage};
use crate::world::EventLog;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaceMove {
    pub spawn: Option<String>,
    pub session: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Departure {
    pub place: PlaceDescriptor,
    pub data_json: Option<String>,
}

#[derive(Debug)]
pub struct Places {
    project_id: String,
    place_id: i64,
    lone_name: String,
    all: Vec<PlaceDescriptor>,
    current: String,
    origin: Option<String>,
    arrival_data: Option<String>,
    arrival_spawn: Option<String>,
    session: Option<String>,
    departing_screen: Option<InstanceId>,
    arriving_screen: Option<InstanceId>,
    outbox: Vec<PlaceRequestMessage>,
    departures: EventLog<Departure>,
}

impl Default for Places {
    fn default() -> Self {
        Self {
            project_id: String::new(),
            place_id: 0,
            lone_name: "Place".to_owned(),
            all: Vec::new(),
            current: String::new(),
            origin: None,
            arrival_data: None,
            arrival_spawn: None,
            session: None,
            departing_screen: None,
            arriving_screen: None,
            outbox: Vec::new(),
            departures: EventLog::default(),
        }
    }
}

impl Places {
    pub fn set_game(&mut self, places: Vec<PlaceDescriptor>, current: &str) {
        if places.is_empty() {
            return;
        }
        self.all = places;
        self.current = current.to_owned();
    }

    pub fn set_lone_name(&mut self, name: &str) {
        self.lone_name = name.to_owned();
    }

    pub fn set_project_id(&mut self, project_id: impl Into<String>) {
        self.project_id = project_id.into();
    }

    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    pub fn set_place_id(&mut self, place_id: i64) {
        self.place_id = place_id;
    }

    pub fn place_id(&self) -> i64 {
        self.place_id
    }

    pub fn set_arrival(
        &mut self,
        from: Option<String>,
        data_json: Option<String>,
        spawn: Option<String>,
    ) {
        self.origin = from;
        self.arrival_data = data_json;
        self.arrival_spawn = spawn;
    }

    pub fn set_session(&mut self, code: Option<String>) {
        self.session = code;
    }

    pub fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    pub fn all(&self) -> &[PlaceDescriptor] {
        &self.all
    }

    pub fn set_current(&mut self, key: &str) {
        self.current = key.to_owned();
    }

    pub fn current_key(&self) -> &str {
        &self.current
    }

    pub fn current(&self) -> PlaceDescriptor {
        let mut place = self
            .all
            .iter()
            .find(|place| place.key == self.current)
            .cloned()
            .or_else(|| {
                (!self.current.is_empty()).then(|| {
                    let mut place =
                        PlaceDescriptor::lone(crate::scene::root_name(&self.current), 0);
                    place.key = self.current.clone();
                    place
                })
            })
            .or_else(|| self.all.first().cloned())
            .unwrap_or_else(|| PlaceDescriptor::lone(&self.lone_name, 0));
        if place.key.is_empty() {
            place.place_id = self.place_id;
        }
        place
    }

    pub fn find(&self, key: &str) -> Option<&PlaceDescriptor> {
        self.all.iter().find(|place| place.key == key)
    }

    pub fn tagged<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a PlaceDescriptor> {
        self.all
            .iter()
            .filter(move |place| place.tags.iter().any(|t| t == tag))
    }

    pub fn origin(&self) -> Option<&PlaceDescriptor> {
        self.origin.as_deref().and_then(|key| self.find(key))
    }

    pub fn origin_key(&self) -> Option<&str> {
        self.origin.as_deref()
    }

    pub fn arrival_data(&self) -> Option<&str> {
        self.arrival_data.as_deref()
    }

    pub fn arrival_spawn(&self) -> Option<&str> {
        self.arrival_spawn.as_deref()
    }

    pub fn resolve(&self, key: &str) -> Result<PlaceDescriptor, String> {
        self.find(key).cloned().ok_or_else(|| {
            let known: Vec<&str> = self.all.iter().map(|place| place.key.as_str()).collect();
            format!(
                "there is no place '{key}' in this game; it has {}",
                if known.is_empty() {
                    "none".to_owned()
                } else {
                    known.join(", ")
                }
            )
        })
    }

    pub fn depart(
        &mut self,
        destination: &PlaceDescriptor,
        data_json: Option<String>,
        options: PlaceMove,
    ) -> Result<bool, String> {
        check_session(&options)?;
        if destination.key == self.current && options.session.is_none() {
            return Ok(false);
        }
        self.departures.push(Departure {
            place: destination.clone(),
            data_json: data_json.clone(),
        });
        self.outbox.push(PlaceRequestMessage {
            players: Vec::new(),
            place_id: destination.place_id,
            place_key: destination.key.clone(),
            spawn: options.spawn,
            session: options.session,
            data_json,
        });
        Ok(true)
    }

    pub fn send(
        &mut self,
        players: Vec<i64>,
        present: &[i64],
        destination: &PlaceDescriptor,
        data_json: Option<String>,
        options: PlaceMove,
    ) -> Result<(), String> {
        check_session(&options)?;
        if players.is_empty() {
            return Err("Send names at least one Player; to move everyone, Go".to_owned());
        }
        if let Some(missing) = players.iter().find(|id| !present.contains(id)) {
            return Err(format!("Send: player {missing} is not in this session"));
        }
        self.outbox.push(PlaceRequestMessage {
            players,
            place_id: destination.place_id,
            place_key: destination.key.clone(),
            spawn: options.spawn,
            session: options.session,
            data_json,
        });
        Ok(())
    }

    pub fn take_requests(&mut self) -> Vec<PlaceRequestMessage> {
        std::mem::take(&mut self.outbox)
    }

    pub fn departures(&self) -> &EventLog<Departure> {
        &self.departures
    }

    pub(crate) fn begin_frame(&mut self) {
        self.departures.begin_frame();
    }

    pub fn set_departing_screen(&mut self, screen: Option<InstanceId>) {
        self.departing_screen = screen;
    }

    pub fn departing_screen(&self) -> Option<InstanceId> {
        self.departing_screen
    }

    pub fn set_arriving_screen(&mut self, screen: Option<InstanceId>) {
        self.arriving_screen = screen;
    }

    pub fn arriving_screen(&self) -> Option<InstanceId> {
        self.arriving_screen
    }
}

fn check_session(options: &PlaceMove) -> Result<(), String> {
    if options.session.as_deref() == Some("") {
        return Err("a session code is not empty".to_owned());
    }
    Ok(())
}
