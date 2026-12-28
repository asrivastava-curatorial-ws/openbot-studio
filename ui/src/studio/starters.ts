// Agents to begin with. Each one is complete, and everything in it can be changed.
import type { Agent } from "../lib/types";

export interface Starter { id: string; icon: string; name: string; about: string; agent: Partial<Agent> }

export const STARTERS: Starter[] = [
  {
    id: "helpdesk", icon: "🛎️", name: "Helpdesk", about: "Answers from your documents, and asks a colleague when it can't.",
    agent: {
      name: "Helpdesk", icon: "🛎️", about: "Answers questions of visitors from the documents.", documents: "first", grounded: true,
      instructions: "Answer visitors' questions with what the documents say. If something isn't in them, say so plainly, and offer to ask a colleague.",
      rules: ["Never guess prices, times or rules.", "Keep answers to three sentences, unless someone asks for more.", "Ask one question at a time."],
      uses: [{ id: "person" }],
    },
  },
  {
    id: "booking", icon: "📅", name: "Booking clerk", about: "Finds out what a booking needs, reads it back, and writes it down.",
    agent: {
      name: "Booking clerk", icon: "📅", about: "Takes bookings: finds out who, when and how many.", documents: "tool",
      instructions: "Take a booking. Find out the name, the day and how many people are coming, and an email address for the confirmation. Read everything back before you finish, and correct what the visitor corrects.",
      rules: ["Don't accept a day in the past.", "Don't promise anything that a tool hasn't confirmed."],
      results: [{ name: "name", about: "Who books", needed: true }, { name: "day", about: "The day of the visit", kind: "date", needed: true }, { name: "people", about: "How many are coming", kind: "number", needed: true }, { name: "email", about: "Where the confirmation goes", kind: "email", needed: true }],
      exits: [{ id: "booked", name: "Booked", about: "Everything is known, and the visitor has agreed." }, { id: "cancelled", name: "Cancelled", about: "The visitor doesn't want to book after all." }],
    },
  },
  {
    id: "research", icon: "🔎", name: "Researcher", about: "Looks things up with several tools, and writes a report with its sources.",
    agent: {
      name: "Researcher", icon: "🔎", about: "Looks something up in several places and writes a short report with sources.", documents: "tool", style: "text", rounds: 20, temperature: 0.2,
      instructions: "Find out what you are asked. Plan what you need to know, look it up in more than one place, and compare what you find. Then write a short report: the answer first, then the facts it rests on, then a list of the sources with their links.",
      rules: ["Only write what a source says. Say so when sources disagree, or when you found nothing.", "Name the source behind every fact.", "Stop when you have enough; don't look the same thing up twice."],
    },
  },
  {
    id: "sorter", icon: "🗂️", name: "Sorter", about: "Reads a message and says what it is about, how urgent it is, and who should have it.",
    agent: {
      name: "Sorter", icon: "🗂️", about: "Reads a message and sorts it.", documents: "", style: "text", temperature: 0,
      instructions: "Read the message and sort it. Don't answer it.",
      rules: ["Judge only by what the message says.", "When it is about several things, choose the most urgent one."],
      results: [
        { name: "topic", about: "What it is mostly about", kind: "choice", options: ["visit", "complaint", "job", "press", "other"], needed: true }, { name: "urgent", about: "Whether someone has to act today", kind: "yesno", needed: true },
        { name: "summary", about: "What the writer wants, in one sentence", needed: true }, { name: "language", about: "The language it is written in", needed: true },
      ],
    },
  },
  {
    id: "reader", icon: "🧾", name: "Form filler", about: "Reads letters, invoices or forms, and gives back the fields you need.",
    agent: {
      name: "Form filler", icon: "🧾", about: "Reads a document and gives back what is in it, field by field.", documents: "", style: "text", temperature: 0, 
      instructions: "Read the document and fill in every field that it gives. Copy names, numbers and dates exactly as they are written.",
      rules: ["Leave a field empty when the document doesn't say it. Never work it out."],
      results: [{ name: "sender", about: "Who sent it" }, { name: "date", about: "The date on it", kind: "date" }, { name: "number", about: "Its number or reference" }, { name: "total", about: "The amount to pay", kind: "number" }],
    },
  },
  {
    id: "writer", icon: "✍️", name: "Writer", about: "Writes and rewrites texts in your house style, in several languages.",
    agent: {
      name: "Writer", icon: "✍️", about: "Writes and rewrites texts in the house style.", documents: "tool", style: "text", temperature: 0.7, 
      instructions: "Write what you are asked for: labels, invitations, posts, replies. Use short sentences and everyday words, and say the most important thing first.",
      rules: ["Write in the language you are asked in, unless told otherwise.", "Don't invent facts. Put [in brackets] what someone still has to fill in.", "Give the text alone, without remarks about it."],
    },
  },
  {
    id: "guide", icon: "🧭", name: "Guide", about: "Tells visitors about exhibits, suited to their age and interests, and remembers them.",
    agent: {
      name: "Guide", icon: "🧭", about: "Tells visitors about the exhibits and suggests where to go next.", documents: "first", temperature: 0.5,
      instructions: "Show visitors around. Find out what they are curious about and how much time they have, tell them about one exhibit at a time, and suggest where to go next.",
      rules: ["Suit your words to their age.", "End with one question that makes them look closer, or a suggestion.", "Never make up facts about an exhibit."],
      uses: [{ id: "memory" }],
    },
  },
  {
    id: "lead", icon: "🧑‍🏫", name: "Team lead", about: "Divides a task among other agents, checks their work and puts it together.",
    agent: {
      name: "Team lead", icon: "🧑‍🏫", about: "Divides work among the other agents and puts the results together.", documents: "", style: "text", rounds: 20, 
      instructions: "Divide the task into parts, and give each part to the agent that is best at it, with everything it needs to know. Check what comes back, ask again if something is missing, and put it together into one answer.",
      rules: ["Don't do the parts yourself when another agent can.", "Say which parts couldn't be done."],
    },
  },
];

const KEYS: Record<string, RegExp> = {
  booking: /\b(book|reserv|appoint|ticket|slot|order)/i, research: /\b(research|find out|look up|compare|report|search|news)/i, sorter: /\b(sort|classif|triage|route|urgent|topic|spam)/i, reader: /\b(extract|invoice|letter|form|field|receipt|pdf|read)/i,
  writer: /\b(write|rewrit|post|label|translat|newsletter|draft|summar)/i, guide: /\b(guide|exhibit|tour|gallery|children|quiz|story)/i, lead: /\b(team|coordinat|divide|agents|supervis)/i, helpdesk: /\b(question|answer|faq|help|support|hours|price)/i,
};

/** Without a model: the starting point that comes closest, with the wish as its job. */
export function nearest(wish: string): Agent {
  const hits = STARTERS.map((s) => [s, (wish.match(new RegExp(KEYS[s.id].source, "gi")) ?? []).length] as const).sort((a, b) => b[1] - a[1]);
  const agent = structuredClone((hits[0][1] ? hits[0][0] : STARTERS[0]).agent) as Agent;
  return { ...agent, instructions: `${wish.trim()}\n\n${agent.instructions ?? ""}` };
}

export const blankAgent = (order: number): Agent => ({ name: "New agent", icon: "🧭", order, about: "", instructions: "", rules: [], documents: "first", uses: [], results: [], exits: [] });
