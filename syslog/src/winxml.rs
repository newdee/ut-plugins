//! A Windows event record, as the Event Log API renders it in XML with its message
//! (`EvtFormatMessage`'s `EvtFormatMessageXml`), read as a line. Apart from the API's calls, so it
//! is tested on every system.

use std::collections::BTreeMap;

use quick_xml::XmlVersion;
use quick_xml::events::Event;
use quick_xml::reader::Reader;
use serde_json::{Map, Value, json};
use ut_logwin::{Hit, Level};

use crate::model::capped_message;

/// What is read of a record.
#[derive(Debug, Default)]
struct Record {
    provider: String,
    event_id: String,
    level: Option<u8>,
    task: String,
    time: String,
    number: String,
    process: String,
    channel: String,
    data: BTreeMap<String, String>,
    /// `UserData`'s values, and nameless `Data`'s, in order.
    values: Vec<String>,
    message: String,
    task_name: String,
}

/// The text of an entity reference: `&amp;` `&#10;`.
fn entity(name: &str) -> String {
    if let Some(number) = name.strip_prefix('#') {
        let code = number.strip_prefix('x').map_or_else(
            || number.parse().ok(),
            |hex| u32::from_str_radix(hex, 16).ok(),
        );
        return code
            .and_then(char::from_u32)
            .map(String::from)
            .unwrap_or_default();
    }
    match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        _ => "",
    }
    .to_owned()
}

fn read(xml: &str) -> Option<Record> {
    let mut reader = Reader::from_str(xml);
    let mut record = Record::default();
    let mut path: Vec<String> = Vec::new();
    let mut data_name: Option<String> = None;
    let mut text = String::new();
    loop {
        match reader.read_event().ok()? {
            Event::Start(element) => {
                let name = element.local_name().as_ref().to_owned();
                if name == "Data" {
                    data_name = element
                        .attributes()
                        .flatten()
                        .find(|attribute| attribute.key.local_name().as_ref() == "Name")
                        .and_then(|attribute| {
                            attribute.normalized_value(XmlVersion::Implicit1_0).ok()
                        })
                        .map(std::borrow::Cow::into_owned);
                }
                path.push(name);
                text.clear();
            }
            Event::Empty(element) => {
                let name = element.local_name();
                for attribute in element.attributes().flatten() {
                    let value = attribute
                        .normalized_value(XmlVersion::Implicit1_0)
                        .map(std::borrow::Cow::into_owned)
                        .unwrap_or_default();
                    match (name.as_ref(), attribute.key.local_name().as_ref()) {
                        ("Provider", "Name") => record.provider = value,
                        ("TimeCreated", "SystemTime") => record.time = value,
                        ("Execution", "ProcessID") => record.process = value,
                        _ => {}
                    }
                }
            }
            Event::Text(part) => text.push_str(&part.xml10_content()),
            Event::CData(part) => text.push_str(&part.xml10_content()),
            Event::GeneralRef(reference) => text.push_str(&entity(&reference.xml10_content())),
            Event::End(_) => {
                let value = std::mem::take(&mut text).trim().to_owned();
                let parent = path
                    .len()
                    .checked_sub(2)
                    .and_then(|at| path.get(at))
                    .map(String::as_str);
                match (parent, path.last().map(String::as_str)) {
                    (Some("System"), Some("EventID")) => record.event_id = value,
                    (Some("System"), Some("Level")) => record.level = value.parse().ok(),
                    (Some("System"), Some("Task")) => record.task = value,
                    (Some("System"), Some("EventRecordID")) => record.number = value,
                    (Some("System"), Some("Channel")) => record.channel = value,
                    (Some("RenderingInfo"), Some("Message")) => record.message = value,
                    (Some("RenderingInfo"), Some("Task")) => record.task_name = value,
                    (Some("EventData"), Some("Data")) => match data_name.take() {
                        Some(name) => {
                            record.data.insert(name, value);
                        }
                        None if !value.is_empty() => record.values.push(value),
                        None => {}
                    },
                    _ if path.iter().any(|name| name == "UserData") && !value.is_empty() => {
                        record.values.push(value);
                    }
                    _ => {}
                }
                path.pop();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Some(record)
}

/// A record's level: 1 critical and 2 error are errors, 3 a warning, 4 and 0 information, 5
/// verbose.
#[must_use]
pub fn level_of(level: u8) -> Level {
    match level {
        1 | 2 => Level::Error,
        3 => Level::Warn,
        5 => Level::Trace,
        _ => Level::Info,
    }
}

/// An event record's XML as a line: none when it is not one.
#[must_use]
pub fn hit_of(xml: &str) -> Option<Hit> {
    let record = read(xml)?;
    let time = chrono::DateTime::parse_from_rfc3339(&record.time)
        .ok()?
        .timestamp_millis();
    if record.channel.is_empty() {
        return None;
    }
    // Without a message (its provider's text is not on this machine): its values, as Event
    // Viewer shows them then.
    let message = if record.message.is_empty() {
        let mut values: Vec<String> = record
            .data
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        values.extend(record.values.iter().cloned());
        values.join("; ")
    } else {
        record.message.clone()
    };
    let mut fields = Map::new();
    for (key, value) in [
        ("provider", &record.provider),
        ("event_id", &record.event_id),
        ("record", &record.number),
        ("process_id", &record.process),
        ("channel", &record.channel),
    ] {
        if !value.is_empty() {
            fields.insert(key.to_owned(), json!(value));
        }
    }
    let task = if record.task_name.is_empty() {
        &record.task
    } else {
        &record.task_name
    };
    if !task.is_empty() && task != "0" {
        fields.insert("task".to_owned(), json!(task));
    }
    if !record.data.is_empty() {
        fields.insert("data".to_owned(), json!(record.data));
    }
    if !record.values.is_empty() {
        fields.insert("values".to_owned(), json!(record.values));
    }
    Some(Hit {
        id: format!("{}:{}", record.channel, record.number),
        time,
        level: record.level.map(level_of),
        source: record.channel.clone(),
        source_field: "channel".to_owned(),
        message: capped_message(&message),
        origin: record.channel,
        fields: ut_logwin::hit::capped(&Value::Object(fields)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECORD: &str = "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='Made-Up-Disk' Guid='{cb017cd2-1f37-4e65-82bc-3e91f6a37559}'/><EventID Qualifiers='49158'>25</EventID><Version>0</Version><Level>2</Level><Task>0</Task><Opcode>0</Opcode><Keywords>0x80000000000000</Keywords><TimeCreated SystemTime='2026-12-10T22:40:21.7039205Z'/><EventRecordID>73382</EventRecordID><Correlation/><Execution ProcessID='4' ThreadID='43104'/><Channel>System</Channel><Computer>made-up-pc</Computer><Security/></System><EventData><Data Name='DeviceName'>\\Device\\MadeUp2</Data><Data Name='VolumeName'>C:</Data></EventData><RenderingInfo Culture='en-US'><Message>The made-up disk &lt;C:&gt; &amp; its copy&#10;were lost.</Message><Level>Error</Level><Task>Disk</Task></RenderingInfo></Event>";

    #[test]
    fn a_record_is_read_with_its_message() {
        let hit = hit_of(RECORD).expect("a line");
        assert_eq!(hit.id, "System:73382");
        assert_eq!(hit.time, 1_796_942_421_703);
        assert_eq!(
            (hit.level, hit.source.as_str()),
            (Some(Level::Error), "System")
        );
        assert_eq!(hit.message, "The made-up disk <C:> & its copy\nwere lost.");
        assert_eq!(hit.fields["provider"], "Made-Up-Disk");
        assert_eq!(hit.fields["event_id"], "25");
        assert_eq!(hit.fields["task"], "Disk");
        assert_eq!(hit.fields["data"]["DeviceName"], "\\Device\\MadeUp2");
        assert!(
            hit.fields.get("computer").is_none(),
            "the machine's name is not kept"
        );
    }

    #[test]
    fn a_record_without_its_message_shows_its_values() {
        let bare = "<Event><System><Provider Name='Gone'/><EventID>7</EventID><Level>3</Level><TimeCreated SystemTime='2026-12-10T06:54:31.2150227Z'/><EventRecordID>9</EventRecordID><Channel>Application</Channel></System><EventData><Data>first</Data><Data>second</Data></EventData></Event>";
        let hit = hit_of(bare).expect("a line");
        assert_eq!(
            (hit.level, hit.message.as_str()),
            (Some(Level::Warn), "first; second")
        );
        let user = "<Event><System><Level>4</Level><TimeCreated SystemTime='2026-12-10T06:54:31Z'/><EventRecordID>10</EventRecordID><Channel>Setup</Channel></System><UserData><Made><Step>one</Step></Made></UserData></Event>";
        assert_eq!(hit_of(user).expect("a line").message, "one");
        assert!(hit_of("<Event><System/></Event>").is_none());
        assert_eq!(level_of(1), Level::Error);
        assert_eq!(level_of(0), Level::Info);
    }
}
