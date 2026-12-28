//! The bot document: what the editor edits, the server stores and an exported file contains.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const FORMAT: &str = "openbot/3";
/// Formats this version opens. Saving writes the newest.
const READS: [&str; 3] = ["openbot/1", "openbot/2", FORMAT];
/// The flow every conversation starts in.
pub const MAIN: &str = "main";

/// Text in several languages, keyed by language code.
pub type L10n = BTreeMap<String, String>;

/// Picks a language, then the fallback language, then anything that has been written.
pub fn pick<'a>(text: &'a L10n, lang: &str, fallback: &str) -> &'a str {
    let filled = |s: &&'a String| !s.trim().is_empty();
    text.get(lang).filter(filled).or_else(|| text.get(fallback).filter(filled)).or_else(|| text.values().find(filled)).map_or("", String::as_str)
}

macro_rules! doc_struct {
    ($(#[$m:meta])* $name:ident { $($(#[$fm:meta])* $field:ident : $ty:ty = $default:expr),* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", default)]
        pub struct $name { $($(#[$fm])* pub $field: $ty),* }
        impl Default for $name {
            fn default() -> Self { Self { $($field: $default),* } }
        }
    };
}

doc_struct!(Bot {
    format: String = FORMAT.into(),
    id: String = String::new(),
    name: String = String::new(),
    description: String = String::new(),
    languages: Vec<String> = vec!["en".into()],
    default_language: String = "en".into(),
    /// Switch language when someone writes in another language the bot speaks.
    auto_language: bool = true,
    /// Answer greetings, thanks and goodbyes that no topic is about.
    small_talk: bool = true,
    /// Languages the bot was not written in, answered by live translation. `*` allows any.
    translate: Vec<String> = vec![],
    variables: BTreeMap<String, Value> = BTreeMap::new(),
    /// Lists of things visitors may name, such as exhibits, by id.
    entities: BTreeMap<String, Entity> = BTreeMap::new(),
    hours: Hours = Hours::default(),
    ai: AiSettings = AiSettings::default(),
    reading: Reading = Reading::default(),
    look: Look = Look::default(),
    kiosk: Kiosk = Kiosk::default(),
    access: Access = Access::default(),
    /// Flows besides the main one, by id.
    flows: BTreeMap<String, FlowInfo> = BTreeMap::new(),
    nodes: BTreeMap<String, Node> = BTreeMap::new(),
    edges: BTreeMap<String, Edge> = BTreeMap::new(),
    /// Workers with a language model: a job, tools and rules, by id.
    agents: BTreeMap<String, Agent> = BTreeMap::new(),
    /// What agents can use besides the bot's own flows, tables and documents, by id.
    tools: BTreeMap<String, Tool> = BTreeMap::new(),
    /// Work that starts by itself, by id.
    routines: BTreeMap<String, Routine> = BTreeMap::new(),
    /// Notes the authors stuck on the canvas.
    notes: BTreeMap<String, Note> = BTreeMap::new(),
    /// Saved test conversations.
    tests: BTreeMap<String, Test> = BTreeMap::new(),
});

doc_struct!(FlowInfo {
    name: String = String::new(),
    order: f64 = 0.0,
    /// What it does, for colleagues and for AI steps that may run it.
    about: String = String::new(),
    /// Variables it needs to be told.
    inputs: Vec<Param> = vec![],
    /// The variable that holds its result.
    output: String = String::new(),
});
doc_struct!(Param {
    name: String = String::new(),
    about: String = String::new(),
    /// text (also when empty), long, number, date, time, yesno, email, choice, file, list or any
    kind: String = String::new(),
    /// Models have to fill it in.
    needed: bool = false,
    /// For `choice`: what there is to choose from. For `list`: the parts that each entry has.
    options: Vec<String> = vec![],
    /// What people see in forms: for the question, and for each of the options in the same order.
    label: L10n = L10n::new(),
    names: Vec<L10n> = vec![],
});

doc_struct!(Agent {
    name: String = String::new(),
    /// An emoji.
    icon: String = "🧭".into(),
    order: f64 = 0.0,
    /// What it is good at, for colleagues and for agents that may ask it.
    about: String = String::new(),
    /// Its job, in the author's words.
    instructions: String = String::new(),
    /// What it must always or never do.
    rules: Vec<String> = vec![],
    /// The model server, by the id of its connection, and the model. Empty takes the bot's.
    server: String = String::new(),
    model: String = String::new(),
    temperature: f64 = 0.3,
    /// The longest answer, in tokens. 0 is as long as its way of speaking needs.
    max_tokens: u32 = 0,
    /// `talk` for a few plain sentences that can be read aloud, `text` for longer answers.
    style: String = "talk".into(),
    /// `first` looks into the documents before every answer, `tool` when the agent wants to. Empty: never.
    documents: String = "first".into(),
    labels: Vec<String> = vec![],
    top: u32 = 4,
    /// Answer only from documents and tools.
    grounded: bool = false,
    uses: Vec<Use> = vec![],
    /// What it has to find out. Stored as variables when it is done.
    results: Vec<Param> = vec![],
    /// The ways its work can end. Each is an exit of the step.
    exits: Vec<Exit> = vec![],
    /// Rounds of tools for one message.
    rounds: u32 = 10,
    /// Letters of its own work it keeps in mind.
    memory: u32 = 24_000,
    /// Messages from before it began.
    history: u32 = 12,
    greeting: L10n = L10n::new(),
    suggest: Vec<L10n> = vec![],
    fallback: L10n = L10n::new(),
});

doc_struct!(Use {
    /// `tool:<id>`, `flow:<id>`, `table:<id>`, `ask:<agent>`, `over:<agent>`, `person` or `memory`
    id: String = String::new(),
    /// For tables: find, add, change and remove.
    may: Vec<String> = vec![],
    /// Who has to agree each time: `visitor`, `staff`, or nobody.
    ask: String = String::new(),
    /// How the visitor is asked. Empty reads out what is about to be done.
    question: L10n = L10n::new(),
    /// How often it may be used in one conversation. 0 is as often as needed.
    most: u32 = 0,
});

doc_struct!(Exit { id: String = String::new(), name: String = String::new(), about: String = String::new() });

doc_struct!(Tool {
    name: String = String::new(),
    order: f64 = 0.0,
    /// What it does and when to use it, for the model.
    about: String = String::new(),
    /// http, code, mcp or email
    kind: String = "http".into(),
    /// What the model fills in, as JSON Schema.
    schema: Value = json!({ "type": "object", "properties": {} }),
    /// Inputs that the model neither sees nor chooses.
    fixed: Vec<Assign> = vec![],

    /// For web requests. `input` holds what the model filled in, `secret` the stored keys.
    method: String = "GET".into(),
    url: String = String::new(),
    query: Vec<Header> = vec![],
    headers: Vec<Header> = vec![],
    /// JSON in which every text is a template or an `=expression`.
    body: Value = Value::Null,
    /// json or form
    encode: String = "json".into(),
    timeout: u32 = 15,
    /// An expression on `response` with what the model gets to see. Empty shows it everything.
    read: String = String::new(),
    /// An expression that has a value when something went wrong all the same.
    error: String = String::new(),

    /// For JavaScript: has `input`, `vars` and `secret`, and returns the result.
    code: String = String::new(),
    /// For MCP: the connection, and the tool's name there.
    server: String = String::new(),
    tool: String = String::new(),
    /// For email: who gets it. Empty lets the agent choose.
    to: String = String::new(),
    /// The most letters of a result that the model reads.
    limit: u32 = 6000,
    origin: Origin = Origin::default(),
});

doc_struct!(Origin {
    /// The address of the description this tool was made from.
    url: String = String::new(),
    /// Which operation in it, such as `GET /v1/shows`.
    id: String = String::new(),
    /// What the service calls it. That often stays when the address changes.
    name: String = String::new(),
    /// What the description said then, to tell its changes from the author's.
    was: Value = Value::Null,
});

doc_struct!(Routine {
    name: String = String::new(),
    order: f64 = 0.0,
    on: bool = false,
    /// What starts it: `time` of day, `every` so many minutes, `cron`, a `call` from another program, a
    /// web `form`, `mail` that arrives, a `row` in a table, a `feed`, a file in a `folder`, a conversation
    /// that `ended`, or another run that `failed`
    when: String = "time".into(),
    at: String = "09:00".into(),
    /// Days of the week, Monday is 0. None means every day.
    days: Vec<u32> = vec![],
    /// Minutes. For conversations: after how long a pause they count as over, or 0 for only when they end.
    every: u32 = 60,
    /// Minute, hour, day, month and weekday, as cron writes them.
    cron: String = "0 9 * * 1-5".into(),
    /// For calls: whether the caller waits for the result, and whether knowing the address is enough.
    reply: bool = true,
    open: bool = false,
    /// For forms: what people see. The questions are the flow's inputs.
    title: L10n = L10n::new(),
    text: L10n = L10n::new(),
    button: L10n = L10n::new(),
    done: L10n = L10n::new(),
    /// For mail: the mailbox, by the id of its connection. For feeds and folders: the address or path.
    source: String = String::new(),
    /// For mail: only from these senders, or with these words. For folders: only these names, such as `*.csv`.
    only: String = String::new(),
    /// For rows: which table, and which changes count (add, change, remove).
    table: String = String::new(),
    may: Vec<String> = vec!["add".into()],
    /// An agent with a task, or a flow.
    agent: String = String::new(),
    task: String = String::new(),
    flow: String = String::new(),
    /// What the flow is told. `event` holds what happened.
    values: Vec<Assign> = vec![],
    /// When OpenBot wasn't running at the time, do it as soon as it is.
    late: bool = false,
    /// How many may run at the same time. More of them wait for their turn.
    at_once: u32 = 1,
    /// Who gets the result by email.
    mail: String = String::new(),
    /// What it gets as `event` while it is tried out. Null makes something up.
    sample: Value = Value::Null,
});

doc_struct!(Entity {
    /// How phrases refer to it: `exhibit` is written `@exhibit`.
    name: String = String::new(),
    values: Vec<EntityValue> = vec![],
});
doc_struct!(EntityValue {
    /// What is stored. Empty stores the label in the default language.
    value: String = String::new(),
    label: L10n = L10n::new(),
    /// Other names for it, in any language.
    words: Vec<String> = vec![],
});

doc_struct!(Hours {
    /// Monday to Sunday, each a list of `["09:30", "18:00"]` spans. Empty means always open.
    days: Vec<Vec<[String; 2]>> = vec![],
    /// Dates it stays closed, such as `2026-01-26`, or `01-26` for every year.
    closed: Vec<String> = vec![],
    /// The time zone these hours are in, such as `Asia/Kolkata`. Empty is the computer's own.
    zone: String = String::new(),
});

doc_struct!(Note {
    flow: String = MAIN.into(),
    x: f64 = 0.0,
    y: f64 = 0.0,
    w: f64 = 240.0,
    h: f64 = 120.0,
    text: String = String::new(),
    color: String = "amber".into(),
});

doc_struct!(Test {
    name: String = String::new(),
    /// Runs this flow by itself, as if this had happened, instead of talking to the bot.
    flow: String = String::new(),
    event: Value = Value::Null,
    /// Runs what this automation runs. Without an event, with the automation's own example.
    routine: String = String::new(),
    /// Talks to this agent alone.
    agent: String = String::new(),
    lang: String = String::new(),
    vars: BTreeMap<String, Value> = BTreeMap::new(),
    steps: Vec<TestStep> = vec![],
    /// What steps get back while testing, by step id, and agents by `tool:<name>`: `{"status": 200, "body": …}`.
    /// `model` is a list of what the language model says, one after the other: texts, or
    /// `{"text": "…", "calls": [{"name": "…", "input": {…}}]}`. Tests then need no model.
    replies: BTreeMap<String, Value> = BTreeMap::new(),
    /// Tables that begin empty. The others begin as they are, and none is changed.
    empty: Vec<String> = vec![],
});
doc_struct!(TestStep {
    /// What the visitor writes. Empty for the greeting.
    say: String = String::new(),
    /// Or the choice they press, by its label or id.
    choose: String = String::new(),
    expect: Vec<Expect> = vec![],
});
doc_struct!(Expect {
    /// says, not, offers, step, var, lang, ended, handoff, tool, notool, result, failed or judge
    kind: String = "says".into(),
    value: String = String::new(),
    /// For `var`: which one.
    var: String = String::new(),
});

doc_struct!(AiSettings {
    /// Empty means the model chosen in Settings.
    model: String = String::new(),
    system: String = String::new(),
    temperature: f64 = 0.3,
    /// The longest reply to a visitor.
    max_tokens: u32 = 400,
});

doc_struct!(Reading {
    /// About how many letters a passage of a document has. Counts for documents that are added from then on.
    size: u32 = 700,
    /// What finds passages for a question: `both`, `words` or `meaning`.
    by: String = "both".into(),
    /// Lets the model put the passages that answer best on top. Takes longer.
    sort: bool = false,
});

doc_struct!(Look {
    title: L10n = L10n::new(),
    subtitle: L10n = L10n::new(),
    accent: String = "#2f81f7".into(),
    theme: String = "dark".into(),
    /// An emoji, `face` for the animated face, `asset:<id>` for a picture or `vrm:<id>` for a 3D character.
    avatar: String = "🤖".into(),
    face: BTreeMap<String, String> = BTreeMap::new(),
    /// Show the avatar large, above the conversation.
    stage: bool = false,
    side: String = "right".into(),
    launcher: L10n = L10n::new(),
    /// Read replies aloud from the start.
    speak: bool = false,
    /// Offer the microphone (needs speech-to-text on the server).
    listen: bool = true,
    show_sources: bool = true,
    /// Ask "Was this helpful?" under answers.
    feedback: bool = false,
    /// Let visitors save the conversation.
    transcript: bool = false,
    /// Carry on with the same conversation when a visitor comes back to the page.
    remember: bool = true,
    /// On websites, a line shown beside the closed chat button after this many seconds. 0 is never.
    invite: L10n = L10n::new(),
    invite_after: u32 = 0,
    /// `rounded` or `square`
    corners: String = "rounded".into(),
    background: String = String::new(),
});

doc_struct!(Kiosk { idle_seconds: u32 = 60, hide_typing: bool = false, hands_free: bool = false, text_scale: f64 = 1.0 });

doc_struct!(Access {
    /// Websites allowed to embed the bot, such as `https://example.org`. Empty allows any site.
    sites: Vec<String> = vec![],
    /// What models in other programs may use (MCP): `flow:<id>`, `agent:<id>` and `documents`.
    tools: Vec<String> = vec![],
    /// Whether knowing the address is enough for that. Otherwise it takes an API key.
    open_tools: bool = false,
});

doc_struct!(Edge { id: String = String::new(), from: String = String::new(), port: String = "next".into(), to: String = String::new() });

doc_struct!(Start {
    /// What starts a flow by itself: `phrases`, `event`, `idle`, or nothing when it only runs when called.
    on: String = String::new(),
    /// Always listening for these.
    phrases: Vec<String> = vec![],
    event: String = String::new(),
    /// Seconds of silence for `idle`.
    after: u32 = 60,
    /// Afterwards, go back to where the visitor was and ask again.
    resume: bool = true,
});

doc_struct!(Message {
    /// Variants; one is picked at random each time.
    texts: Vec<L10n> = vec![L10n::new()],
    /// A picture (`asset:<id>`), sound (`audio:`), video (`video:`), file (`file:`) or web address.
    image: String = String::new(),
    alt: L10n = L10n::new(),
    links: Vec<Link> = vec![],
});
doc_struct!(Link { label: L10n = L10n::new(), url: String = String::new() });

doc_struct!(Choice {
    id: String = String::new(),
    label: L10n = L10n::new(),
    /// Stored in the variable instead of the label.
    value: String = String::new(),
    synonyms: Vec<String> = vec![],
    image: String = String::new(),
    note: L10n = L10n::new(),
    /// Only offered when this expression is true.
    when: String = String::new(),
});

doc_struct!(Question {
    /// In a form: which field this is, and what to call it in the summary.
    id: String = String::new(),
    label: L10n = L10n::new(),
    /// In a form: only asked when this expression is true.
    when: String = String::new(),
    text: L10n = L10n::new(),
    /// text, number, email, phone, url, yesno, choice, choices, date, time, rating, file, location, or
    /// `entity:<id>` for one of a list
    expect: String = "text".into(),
    var: String = String::new(),
    choices: Vec<Choice> = vec![],
    /// An expression with more choices: a list of texts, or of rows.
    list: String = String::new(),
    /// For rows: the columns to show, store and picture.
    list_label: String = String::new(),
    list_value: String = String::new(),
    list_image: String = String::new(),
    list_note: String = String::new(),
    /// How choices are drawn: buttons, list or cards. For ratings: stars, faces or numbers.
    show: String = String::new(),
    pattern: String = String::new(),
    /// Limits for numbers, dates, times and ratings. `=today()` calculates.
    min: String = String::new(),
    max: String = String::new(),
    /// For files: `image` or `any`.
    accept: String = "image".into(),
    /// May be skipped.
    optional: bool = false,
    /// On its own, not in a form: isn't asked when an earlier message has answered it already.
    skip_known: bool = false,
    /// For any text: the message that chose the topic is the answer when it says more than a few words.
    from_message: bool = false,
    retry: L10n = L10n::new(),
    max_retries: u32 = 2,
});

doc_struct!(Form {
    /// Said before the first question.
    text: L10n = L10n::new(),
    fields: Vec<Question> = vec![],
    /// Let the model find answers in longer messages.
    use_ai: bool = false,
    /// Read everything back and ask whether it is right.
    confirm: bool = false,
    /// Also store all answers together.
    var: String = String::new(),
});

doc_struct!(Intent {
    id: String = String::new(),
    label: String = String::new(),
    phrases: Vec<String> = vec![],
});

doc_struct!(Route {
    text: L10n = L10n::new(),
    /// Wait for a new message. Off routes the message that is already there.
    wait: bool = true,
    intents: Vec<Intent> = vec![],
    threshold: f64 = 0.55,
    /// Ask the model when no phrase matches well enough.
    use_ai: bool = false,
    /// Questions to offer as buttons while waiting.
    suggest: Vec<L10n> = vec![],
});

doc_struct!(Branch { id: String = String::new(), label: String = String::new(), expr: String = String::new() });
doc_struct!(Condition { branches: Vec<Branch> = vec![] });
doc_struct!(Assign { var: String = String::new(), value: String = String::new() });
doc_struct!(SetVars { items: Vec<Assign> = vec![] });

doc_struct!(Ai {
    /// The model server, by the id of its connection, and the model. Empty takes the bot's.
    server: String = String::new(),
    model: String = String::new(),
    /// The longest answer, in tokens. 0 is what the bot allows, and more where no visitor has to listen.
    max_tokens: u32 = 0,
    /// What it has to find out. The answer is then an object with these parts.
    results: Vec<Param> = vec![],
    /// An expression with pictures to look at.
    pictures: String = String::new(),
    instructions: String = String::new(),
    input: String = "{{last}}".into(),
    /// auto, answer or wait
    start: String = "auto".into(),
    use_knowledge: bool = true,
    /// Reply only from the knowledge base; never guess.
    grounded: bool = false,
    top: u32 = 4,
    history: u32 = 8,
    /// Keep chatting until someone says an exit phrase.
    keep_going: bool = false,
    exits: Vec<String> = vec![],
    var: String = String::new(),
    fallback: L10n = L10n::new(),
    /// Off: only store the answer.
    say: bool = true,
    /// Flows the model may run by itself.
    flows: Vec<String> = vec![],
    /// Only read documents with one of these labels.
    labels: Vec<String> = vec![],
    suggest: Vec<L10n> = vec![],
});

doc_struct!(Employ {
    /// Which agent this step puts to work.
    agent: String = String::new(),
    /// What it is told.
    input: String = "{{last}}".into(),
    /// auto, answer or wait
    start: String = "auto".into(),
    /// Go on talking until the job is done or the visitor says goodbye.
    keep_going: bool = true,
    exits: Vec<String> = vec![],
    /// Off: works in silence and only stores its answer.
    say: bool = true,
    var: String = String::new(),
});

doc_struct!(Knowledge {
    query: String = "{{last}}".into(),
    start: String = "auto".into(),
    top: u32 = 3,
    min_score: f64 = 0.35,
    say: bool = true,
    var: String = String::new(),
    labels: Vec<String> = vec![],
});

doc_struct!(Header { name: String = String::new(), value: String = String::new() });
doc_struct!(Api {
    method: String = "GET".into(),
    url: String = String::new(),
    headers: Vec<Header> = vec![],
    body: String = String::new(),
    timeout: u32 = 10,
    save: Vec<Assign> = vec![],
});

doc_struct!(Handoff {
    text: L10n = L10n::new(),
    note: String = String::new(),
    /// Seconds to wait for a first human reply before taking the "no reply" exit.
    timeout: u32 = 120,
    /// Outside opening hours, take the "no reply" exit at once.
    in_hours: bool = false,
    /// Which of your teams should answer.
    team: String = String::new(),
});

doc_struct!(End {
    text: L10n = L10n::new(),
    /// A run without a visitor counts as failed, for this reason.
    failed: String = String::new(),
    /// Go back to the flow that called this one, instead of ending the conversation.
    back: bool = false,
    /// Names the way out, so the calling step can tell results apart.
    exit: String = String::new(),
});

doc_struct!(Call {
    flow: String = String::new(),
    values: Vec<Assign> = vec![],
    /// Come back here afterwards. Off jumps for good.
    back: bool = true,
});
doc_struct!(Pause {
    seconds: f64 = 2.0,
    typing: bool = true,
    /// seconds, minutes, hours or days
    unit: String = "seconds".into(),
    /// An expression with a date and time instead.
    at: String = String::new(),
    /// Go on earlier when another program calls the run's address.
    call: bool = false,
});
doc_struct!(Way { id: String = String::new(), label: String = String::new(), share: f64 = 50.0 });
doc_struct!(Split { ways: Vec<Way> = vec![] });
doc_struct!(Loop { list: String = String::new(), item: String = "item".into(), index: String = String::new() });
doc_struct!(Code {
    /// JavaScript. `vars`, `last` and `lang` are there; changed `vars` are kept.
    code: String = String::new(),
    save: Vec<Assign> = vec![],
    timeout: u32 = 5,
});
doc_struct!(Filter {
    column: String = String::new(),
    /// is, not, contains, less, more, atleast, atmost, empty or filled
    is: String = "is".into(),
    value: String = String::new(),
});
doc_struct!(Table {
    table: String = String::new(),
    /// find, add, change, remove or count
    op: String = "find".into(),
    filters: Vec<Filter> = vec![],
    /// The columns to fill in.
    values: Vec<Assign> = vec![],
    sort: String = String::new(),
    descending: bool = false,
    top: u32 = 10,
    var: String = String::new(),
});
doc_struct!(Email {
    to: String = String::new(),
    reply_to: String = String::new(),
    subject: L10n = L10n::new(),
    text: L10n = L10n::new(),
    /// The text is Markdown: headings, lists and tables look like some.
    rich: bool = false,
    /// An expression with files to attach.
    files: String = String::new(),
});
doc_struct!(Later {
    flow: String = String::new(),
    after: f64 = 1.0,
    /// minutes, hours or days
    unit: String = "days".into(),
    /// An expression with a date and time instead, such as `=visit_date`.
    at: String = String::new(),
    /// Take a planned message back.
    cancel: bool = false,
});
doc_struct!(Track { name: String = String::new(), values: Vec<Assign> = vec![] });

doc_struct!(Data {
    /// An expression with the list to begin with.
    list: String = String::new(),
    ops: Vec<Op> = vec![],
    var: String = String::new(),
});
doc_struct!(Op {
    /// filter, sort, limit, unique, pick, group, join, split or chunk
    what: String = "filter".into(),
    /// The columns it is about.
    columns: Vec<String> = vec![],
    /// For filter: every one has to hold.
    filters: Vec<Filter> = vec![],
    /// An expression on `it`: what has to be true, or what to sort by.
    expr: String = String::new(),
    descending: bool = false,
    /// For pick: new columns, worked out from `it`, and whether the others stay.
    values: Vec<Assign> = vec![],
    keep: bool = true,
    /// For group: what to say about each group.
    sums: Vec<Sum> = vec![],
    /// For limit and chunk.
    count: String = "10".into(),
    skip: String = String::new(),
    /// For join: the other list, the columns that have to match, and which rows stay (`left`, `both` or `missing`).
    list: String = String::new(),
    key: String = String::new(),
    other: String = String::new(),
    how: String = "left".into(),
});
doc_struct!(Sum {
    name: String = String::new(),
    /// count, sum, average, smallest, largest, first, last or list
    how: String = "count".into(),
    column: String = String::new(),
});

doc_struct!(Batch {
    /// `each`: one flow for every item of a list. `all`: several flows, once each.
    what: String = "each".into(),
    flow: String = String::new(),
    flows: Vec<String> = vec![],
    list: String = String::new(),
    /// What a flow calls its item.
    item: String = "item".into(),
    values: Vec<Assign> = vec![],
    /// How many run at the same time.
    at_once: u32 = 4,
    var: String = String::new(),
});

doc_struct!(Approve {
    title: String = String::new(),
    /// What colleagues read.
    text: String = String::new(),
    /// What they fill in.
    fields: Vec<Question> = vec![],
    /// What they can press. Each is an exit.
    ways: Vec<Exit> = vec![
        Exit { id: "yes".into(), name: "Approve".into(), about: String::new() },
        Exit { id: "no".into(), name: "Decline".into(), about: String::new() },
    ],
    /// How long to wait for them, in minutes, hours or days.
    wait: f64 = 2.0,
    unit: String = "days".into(),
    team: String = String::new(),
    /// Also ask by email.
    mail: String = String::new(),
    /// What a visitor is told meanwhile.
    say: L10n = L10n::new(),
    var: String = String::new(),
});

doc_struct!(Answer {
    status: u32 = 200,
    headers: Vec<Header> = vec![],
    /// JSON with expressions in it, or text.
    body: String = String::new(),
});

doc_struct!(FileWork {
    /// read, make, save or list
    op: String = "read".into(),
    /// The file to read: `{{file}}`, a web address, or a path in a folder that Settings allows.
    file: String = String::new(),
    /// What to make of it: text, rows, json or base64. Empty goes by the kind of file.
    form: String = String::new(),
    /// The file to make, and what it holds.
    name: String = String::new(),
    kind: String = "csv".into(),
    data: String = String::new(),
    /// A folder that Settings allows. Empty keeps it with the bot's files.
    folder: String = String::new(),
    var: String = String::new(),
});

doc_struct!(Sql {
    /// The database, by the id of its connection.
    server: String = String::new(),
    /// With `:name` for each value.
    query: String = String::new(),
    values: Vec<Assign> = vec![],
    top: u32 = 1000,
    var: String = String::new(),
});

doc_struct!(UseTool { tool: String = String::new(), values: Vec<Assign> = vec![], var: String = String::new(), save: Vec<Assign> = vec![] });

doc_struct!(Retry {
    /// How often to try again when a step fails, and how many seconds to wait before that.
    times: u32 = 0,
    wait: f64 = 2.0,
});

// Questions are the largest by far and also the most common, so a box would save nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Start(Start),
    Message(Message),
    Question(Question),
    Route(Route),
    Condition(Condition),
    Set(SetVars),
    Ai(Ai),
    Agent(Employ),
    Knowledge(Knowledge),
    Api(Api),
    Handoff(Handoff),
    End(End),
    Flow(Call),
    Form(Form),
    Table(Table),
    Code(Code),
    Loop(Loop),
    Split(Split),
    Pause(Pause),
    Email(Email),
    Later(Later),
    Track(Track),
    Data(Data),
    Batch(Batch),
    Approve(Approve),
    Answer(Answer),
    File(FileWork),
    Sql(Sql),
    Tool(UseTool),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawNode", into = "RawNode")]
pub struct Node {
    pub id: String,
    /// The flow it belongs to.
    pub flow: String,
    pub title: String,
    pub x: f64,
    pub y: f64,
    /// Switched off: flows walk past it.
    pub off: bool,
    /// For colleagues.
    pub note: String,
    pub retry: Retry,
    /// While authors try the bot out, the step gives this instead of doing its work.
    pub pin: Value,
    pub kind: Kind,
}

#[derive(Clone, Serialize, Deserialize)]
struct RawNode {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default = "main_flow", skip_serializing_if = "is_main")]
    flow: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    off: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    note: String,
    #[serde(default, skip_serializing_if = "once")]
    retry: Retry,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pin: Value,
    #[serde(default = "empty")]
    data: Value,
}

fn once(r: &Retry) -> bool {
    *r == Retry::default()
}

fn empty() -> Value {
    json!({})
}

fn main_flow() -> String {
    MAIN.into()
}

fn is_main(flow: &String) -> bool {
    flow == MAIN
}

impl Node {
    pub fn new(id: &str, flow: &str, kind: Kind) -> Self {
        Self { id: id.into(), flow: flow.into(), title: String::new(), x: 0.0, y: 0.0, off: false, note: String::new(), retry: Retry::default(), pin: Value::Null, kind }
    }
}

impl TryFrom<RawNode> for Node {
    type Error = String;
    fn try_from(raw: RawNode) -> Result<Self, String> {
        fn data<T: serde::de::DeserializeOwned>(raw: &RawNode) -> Result<T, String> {
            serde_json::from_value(raw.data.clone()).map_err(|e| format!("node {}: {e}", raw.id))
        }
        let kind = match raw.kind.as_str() {
            "start" => Kind::Start(data(&raw)?),
            "message" => Kind::Message(data(&raw)?),
            "question" => Kind::Question(data(&raw)?),
            "route" => Kind::Route(data(&raw)?),
            "condition" => Kind::Condition(data(&raw)?),
            "set" => Kind::Set(data(&raw)?),
            "ai" => Kind::Ai(data(&raw)?),
            "agent" => Kind::Agent(data(&raw)?),
            "knowledge" => Kind::Knowledge(data(&raw)?),
            "api" => Kind::Api(data(&raw)?),
            "handoff" => Kind::Handoff(data(&raw)?),
            "end" => Kind::End(data(&raw)?),
            "flow" => Kind::Flow(data(&raw)?),
            "form" => Kind::Form(data(&raw)?),
            "table" => Kind::Table(data(&raw)?),
            "code" => Kind::Code(data(&raw)?),
            "loop" => Kind::Loop(data(&raw)?),
            "split" => Kind::Split(data(&raw)?),
            "pause" => Kind::Pause(data(&raw)?),
            "email" => Kind::Email(data(&raw)?),
            "later" => Kind::Later(data(&raw)?),
            "track" => Kind::Track(data(&raw)?),
            "data" => Kind::Data(data(&raw)?),
            "batch" => Kind::Batch(data(&raw)?),
            "approve" => Kind::Approve(data(&raw)?),
            "answer" => Kind::Answer(data(&raw)?),
            "file" => Kind::File(data(&raw)?),
            "sql" => Kind::Sql(data(&raw)?),
            "tool" => Kind::Tool(data(&raw)?),
            other => return Err(format!("node {}: unknown type \"{other}\"", raw.id)),
        };
        Ok(Node { id: raw.id, flow: raw.flow, title: raw.title, x: raw.x, y: raw.y, off: raw.off, note: raw.note, retry: raw.retry, pin: raw.pin, kind })
    }
}

impl From<Node> for RawNode {
    fn from(n: Node) -> Self {
        let data = match &n.kind {
            Kind::Start(d) if n.flow == MAIN && *d == Start::default() => json!({}),
            Kind::Start(d) => json!(d),
            Kind::Message(d) => json!(d),
            Kind::Question(d) => json!(d),
            Kind::Route(d) => json!(d),
            Kind::Condition(d) => json!(d),
            Kind::Set(d) => json!(d),
            Kind::Ai(d) => json!(d),
            Kind::Agent(d) => json!(d),
            Kind::Knowledge(d) => json!(d),
            Kind::Api(d) => json!(d),
            Kind::Handoff(d) => json!(d),
            Kind::End(d) => json!(d),
            Kind::Flow(d) => json!(d),
            Kind::Form(d) => json!(d),
            Kind::Table(d) => json!(d),
            Kind::Code(d) => json!(d),
            Kind::Loop(d) => json!(d),
            Kind::Split(d) => json!(d),
            Kind::Pause(d) => json!(d),
            Kind::Email(d) => json!(d),
            Kind::Later(d) => json!(d),
            Kind::Track(d) => json!(d),
            Kind::Data(d) => json!(d),
            Kind::Batch(d) => json!(d),
            Kind::Approve(d) => json!(d),
            Kind::Answer(d) => json!(d),
            Kind::File(d) => json!(d),
            Kind::Sql(d) => json!(d),
            Kind::Tool(d) => json!(d),
        };
        RawNode { kind: n.kind.name().into(), id: n.id, flow: n.flow, title: n.title, x: n.x, y: n.y, off: n.off, note: n.note, retry: n.retry, pin: n.pin, data }
    }
}

impl Kind {
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Start(_) => "start",
            Kind::Message(_) => "message",
            Kind::Question(_) => "question",
            Kind::Route(_) => "route",
            Kind::Condition(_) => "condition",
            Kind::Set(_) => "set",
            Kind::Ai(_) => "ai",
            Kind::Agent(_) => "agent",
            Kind::Knowledge(_) => "knowledge",
            Kind::Api(_) => "api",
            Kind::Handoff(_) => "handoff",
            Kind::End(_) => "end",
            Kind::Flow(_) => "flow",
            Kind::Form(_) => "form",
            Kind::Table(_) => "table",
            Kind::Code(_) => "code",
            Kind::Loop(_) => "loop",
            Kind::Split(_) => "split",
            Kind::Pause(_) => "pause",
            Kind::Email(_) => "email",
            Kind::Later(_) => "later",
            Kind::Track(_) => "track",
            Kind::Data(_) => "data",
            Kind::Batch(_) => "batch",
            Kind::Approve(_) => "approve",
            Kind::Answer(_) => "answer",
            Kind::File(_) => "file",
            Kind::Sql(_) => "sql",
            Kind::Tool(_) => "tool",
        }
    }
}

impl Question {
    /// Whether it is answered by picking from a list.
    pub fn picks(&self) -> bool {
        matches!(self.expect.as_str(), "choice" | "choices")
    }
}

impl Bot {
    /// The exits of a step. The editor draws one dot per port.
    pub fn ports(&self, node: &Node) -> Vec<String> {
        let named = |ids: Vec<&String>| ids.into_iter().cloned().chain(["else".to_string()]).collect::<Vec<_>>();
        match &node.kind {
            Kind::Start(_) | Kind::Message(_) | Kind::Set(_) | Kind::Pause(_) | Kind::Later(_) | Kind::Track(_) | Kind::Answer(_) => vec!["next".into()],
            Kind::Question(q) => match q.expect.as_str() {
                "choice" if q.list.trim().is_empty() => named(q.choices.iter().map(|c| &c.id).collect()),
                // Choices from a list are only known later, so they share one exit.
                "choice" => q.choices.iter().map(|c| c.id.clone()).chain(["next".into(), "else".into()]).collect(),
                "yesno" => vec!["yes".into(), "no".into(), "else".into()],
                _ => vec!["next".into(), "else".into()],
            },
            Kind::Route(r) => named(r.intents.iter().map(|i| &i.id).collect()),
            Kind::Condition(c) => named(c.branches.iter().map(|b| &b.id).collect()),
            Kind::Split(s) => s.ways.iter().map(|w| w.id.clone()).collect(),
            Kind::Loop(_) => vec!["each".into(), "next".into()],
            Kind::Approve(a) => named(a.ways.iter().map(|w| &w.id).collect()),
            Kind::Agent(e) => {
                let own = self.agents.get(&e.agent).into_iter().flat_map(|a| a.exits.iter().map(|x| x.id.clone()));
                own.chain(["next".into(), "else".into()]).collect()
            }
            Kind::Flow(c) if c.back => self.exits(&c.flow).into_iter().chain(["next".into()]).collect(),
            Kind::Flow(_) | Kind::End(_) => vec![],
            Kind::Ai(_)
            | Kind::Knowledge(_)
            | Kind::Api(_)
            | Kind::Handoff(_)
            | Kind::Form(_)
            | Kind::Table(_)
            | Kind::Code(_)
            | Kind::Email(_)
            | Kind::Data(_)
            | Kind::Batch(_)
            | Kind::File(_)
            | Kind::Sql(_)
            | Kind::Tool(_) => vec!["next".into(), "else".into()],
        }
    }

    /// The named ways out of a flow, in reading order.
    pub fn exits(&self, flow: &str) -> Vec<String> {
        let mut ends: Vec<(&Node, &str)> = self
            .nodes
            .values()
            .filter(|n| n.flow == flow)
            .filter_map(|n| match &n.kind {
                Kind::End(e) if e.back && !e.exit.trim().is_empty() => Some((n, e.exit.trim())),
                _ => None,
            })
            .collect();
        ends.sort_by(|a, b| (a.0.y, a.0.x).partial_cmp(&(b.0.y, b.0.x)).unwrap_or(std::cmp::Ordering::Equal));
        let mut out: Vec<String> = Vec::new();
        for (_, exit) in ends {
            if exit != "next" && !out.iter().any(|o| o == exit) {
                out.push(exit.into());
            }
        }
        out
    }

    pub fn next(&self, node: &str, port: &str) -> Option<&str> {
        self.edges.values().find(|e| e.from == node && e.port == port).map(|e| e.to.as_str()).filter(|to| self.nodes.contains_key(*to))
    }

    pub fn start(&self) -> Option<&str> {
        self.start_of(MAIN).map(|(id, _)| id)
    }

    pub fn start_of(&self, flow: &str) -> Option<(&str, &Start)> {
        self.nodes.values().filter(|n| n.flow == flow).find_map(|n| match &n.kind {
            Kind::Start(s) => Some((n.id.as_str(), s)),
            _ => None,
        })
    }

    /// Whether the bot may answer in a language it was not written in.
    pub fn translates(&self, lang: &str) -> bool {
        !lang.is_empty() && self.translate.iter().any(|t| t == "*" || t == lang)
    }

    pub fn flow_name<'a>(&'a self, flow: &'a str) -> &'a str {
        self.flows.get(flow).map(|f| f.name.trim()).filter(|n| !n.is_empty()).unwrap_or(if flow == MAIN { "Main flow" } else { flow })
    }

    pub fn agent_name(&self, id: &str) -> &str {
        self.agents.get(id).map(|a| a.name.trim()).filter(|n| !n.is_empty()).unwrap_or("The agent")
    }

    /// This bot with nothing in it but one agent: for trying it out, and for work without a visitor.
    pub fn alone(&self, agent: &str, task: &str) -> Self {
        let mut bot = self.clone();
        let step = Employ {
            agent: agent.into(),
            input: if task.trim().is_empty() { "{{last}}".into() } else { task.into() },
            start: if task.trim().is_empty() { "wait" } else { "now" }.into(),
            keep_going: task.trim().is_empty(),
            var: "result".into(),
            ..Default::default()
        };
        // Other flows stay, because the agent may use them.
        bot.nodes.retain(|_, n| n.flow != MAIN);
        bot.edges.retain(|_, e| bot.nodes.contains_key(&e.from));
        let node = |id: &str, kind: Kind| (id.to_string(), Node::new(id, MAIN, kind));
        bot.nodes.extend([node("start", Kind::Start(Start::default())), node("agent", Kind::Agent(step))]);
        bot.edges.insert("alone".into(), Edge { id: "alone".into(), from: "start".into(), to: "agent".into(), ..Default::default() });
        bot
    }

    /// Checks things the editor must never be able to break.
    pub fn check(&self) -> Result<(), String> {
        if !READS.contains(&self.format.as_str()) {
            return Err(format!("this file needs a newer version of OpenBot Studio (format \"{}\")", self.format));
        }
        for flow in [MAIN].into_iter().chain(self.flows.keys().map(String::as_str)) {
            if self.nodes.values().filter(|n| n.flow == flow && matches!(n.kind, Kind::Start(_))).count() != 1 {
                return Err(format!("\"{}\" needs exactly one Start step", self.flow_name(flow)));
            }
        }
        if let Some(n) = self.nodes.values().find(|n| n.flow != MAIN && !self.flows.contains_key(&n.flow)) {
            return Err(format!("step {} belongs to a flow that doesn't exist", n.id));
        }
        if self.nodes.len() > 5000 || self.edges.len() > 15_000 || self.flows.len() > 500 {
            return Err("this bot is too large".into());
        }
        if let Some((k, _)) = self.nodes.iter().find(|(k, n)| **k != n.id) {
            return Err(format!("step {k} is stored under the wrong id"));
        }
        if self.languages.is_empty() || !self.languages.contains(&self.default_language) {
            return Err("the default language must be one of the bot's languages".into());
        }
        Ok(())
    }

    /// Brings a file from an earlier version up to date.
    pub fn upgrade(&mut self) {
        self.format = FORMAT.into();
        // 0.1 wrote 0.3 as 0.30000001192092896.
        let tidy = |n: &mut f64| *n = (*n * 10_000.0).round() / 10_000.0;
        tidy(&mut self.ai.temperature);
        tidy(&mut self.kiosk.text_scale);
        for n in self.nodes.values_mut() {
            match &mut n.kind {
                Kind::Route(r) => tidy(&mut r.threshold),
                Kind::Knowledge(k) => tidy(&mut k.min_score),
                _ => {}
            }
        }
    }
}
