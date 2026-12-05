"use client";

import { useEffect, useState } from "react";
import { GitBranch, TriangleAlert, Users } from "lucide-react";
import type { CoworkFriend, CoworkMe, CoworkView, CoworkWork } from "../../../protocol/src/cowork";
import { Pill } from "@/components/pill";
import { FIELD, Label } from "@/components/controls";
import { daemon, request } from "@/lib/connection";
import { timeAgo } from "@/lib/format";
import { errorText } from "@/lib/labels";
import { cn } from "@/lib/utils";

const CARD = "rounded-[14px] border border-card-stroke bg-card p-4";
const COLUMN = "cowork-enter min-w-0 rounded-[12px] border border-card-stroke bg-canvas/40 p-3 transition-colors duration-200";
const MAX_FILES = 6;

// CoWork: what a friend's Tjommie shares about their work in the same repository, through a hidden ref on the shared remote.
export function CoworkCard({ projectId, connected }: { projectId: string; connected: boolean }) {
  const [view, setView] = useState<CoworkView | null>(null), [problem, setProblem] = useState<string | null>(null), [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState(false), [name, setName] = useState(""), [remote, setRemote] = useState("origin");
  useEffect(() => {
    if (!connected) return;
    let live = true;
    const read = () => void request("cowork.get", { projectId }).then((next) => { if (live) setView(next); }, (error: unknown) => { if (live) setProblem(errorText(error)); });
    read();
    const unsubscribe = daemon().subscribe((event) => { if (event.event === "project.updated" && event.data.id === projectId) read(); });
    return () => { live = false; unsubscribe(); };
  }, [projectId, connected]);
  async function act(operation: () => Promise<CoworkView>): Promise<void> {
    setBusy(true); setProblem(null);
    try { setView(await operation()); } catch (error) { setProblem(errorText(error)); } finally { setBusy(false); }
  }
  function startEditing(): void { setName(view?.settings?.name ?? ""); setRemote(view?.settings?.remote ?? "origin"); setEditing(true); }
  const settings = view?.settings, on = !!settings?.enabled;
  const save = (enabled: boolean) => act(() => request("cowork.configure", { projectId, enabled, name: enabled ? name : settings?.name ?? name, remote: enabled ? remote : settings?.remote ?? remote }).then((next) => { setEditing(false); return next; }));
  const pending = view?.friends.filter((friend) => friend.state === "pending") ?? [], friends = view?.friends.filter((friend) => friend.state === "friend") ?? [];
  const shared = new Set(friends.flatMap((friend) => friend.overlap));
  const clashes = friends.filter((friend) => friend.overlap.length);

  return <section aria-label="CoWork" className={CARD}>
    <div className="flex flex-wrap items-center justify-between gap-3">
      <div className="flex min-w-0 items-center gap-2"><Users className="size-4 shrink-0 text-secondary" aria-hidden />
        <h3 className="text-[14px] font-semibold leading-[20px] text-title">CoWork</h3>
        {on && <span className="truncate text-[12px] leading-[18px] text-secondary">as {settings.name}{view?.lastSyncAt ? ` · synced ${timeAgo(view.lastSyncAt)}` : ""}</span>}
        {busy && <span aria-hidden className="size-1.5 animate-pulse rounded-full bg-working" />}
      </div>
      <div className="flex flex-wrap gap-2">
        {on && !editing && <><Pill className="max-sm:min-h-11" disabled={busy || !connected} onClick={() => void act(() => request("cowork.sync", { projectId }))}>Sync now</Pill>
          <Pill className="max-sm:min-h-11" disabled={busy || !connected} onClick={startEditing}>Edit</Pill>
          <Pill className="max-sm:min-h-11" disabled={busy || !connected} onClick={() => void save(false)}>Turn off</Pill></>}
        {!on && !editing && <Pill primary className="max-sm:min-h-11" disabled={busy || !connected || !view} onClick={startEditing}>Turn on CoWork</Pill>}
      </div>
    </div>
    {!on && !editing && <p className="mt-2 text-[13px] leading-[18px] text-secondary">Work alongside a friend on this repository.</p>}
    {editing && <form className="cowork-enter mt-3 grid gap-3" onSubmit={(event) => { event.preventDefault(); void save(true); }}>
      <div className="grid gap-3 sm:grid-cols-2">
        <div><Label htmlFor="cowork-name">Your name</Label><input id="cowork-name" className={`${FIELD} mt-1 h-11`} value={name} maxLength={40} onChange={(event) => setName(event.target.value)} required /></div>
        <div><Label htmlFor="cowork-remote">Git remote</Label><input id="cowork-remote" className={`${FIELD} mt-1 h-11`} value={remote} maxLength={64} onChange={(event) => setRemote(event.target.value)} required /></div>
      </div>
      <p className="text-[12px] leading-[18px] text-secondary">Your task titles, branch names and changed file paths are pushed to {remote || "the remote"}, where anyone with access to the repository can read them.</p>
      <div className="flex flex-wrap gap-2"><Pill primary type="submit" className="max-sm:min-h-11" disabled={busy || !name.trim()}>Save and turn on</Pill><Pill className="max-sm:min-h-11" disabled={busy} onClick={() => setEditing(false)}>Cancel</Pill></div>
    </form>}
    {(problem ?? view?.problem) && <p role="alert" className="mt-2 text-[12px] leading-[18px] text-danger">Couldn&apos;t sync: {problem ?? view?.problem}</p>}
    {on && <div className="mt-3 space-y-3">
      {clashes.length > 0 && <div role="status" className="cowork-enter flex items-start gap-2 rounded-[10px] border border-waiting-stroke bg-waiting-fill px-3 py-2 text-[12px] leading-[18px] text-text">
        <TriangleAlert className="mt-0.5 size-3.5 shrink-0" aria-hidden />
        <div>{clashes.map((friend) => <p key={friend.id}>You and {friend.name} are both changing {friend.overlap.slice(0, 3).join(", ")}{friend.overlap.length > 3 ? ` and ${friend.overlap.length - 3} more` : ""}. Your agents have been told.</p>)}</div>
      </div>}
      {pending.map((friend) => <div key={friend.id} className="cowork-enter flex flex-wrap items-center justify-between gap-2 rounded-[10px] bg-pill px-3 py-2">
        <span className="text-[13px] leading-[18px] text-text">Add {friend.name} as a friend?</span>
        <span className="flex gap-2"><Pill primary className="max-sm:min-h-11" disabled={busy} onClick={() => void act(() => request("cowork.setFriend", { projectId, friendId: friend.id, state: "friend" }))}>Add</Pill>
          <Pill className="max-sm:min-h-11" disabled={busy} onClick={() => void act(() => request("cowork.setFriend", { projectId, friendId: friend.id, state: "ignored" }))}>Ignore</Pill></span>
      </div>)}
      <div className="grid gap-3 md:grid-cols-2">
        <YouColumn me={view?.me ?? null} name={settings.name} shared={shared} />
        {friends.map((friend) => <FriendColumn key={friend.id} friend={friend} busy={busy} onRemove={() => void act(() => request("cowork.setFriend", { projectId, friendId: friend.id, state: "removed" }))} />)}
        {!friends.length && <div className={cn(COLUMN, "flex items-center")}><p className="text-[13px] leading-[18px] text-secondary">{pending.length ? "Add your friend to see what they are working on." : "No friends yet. When a friend turns on CoWork for the same repository, they appear here after the next sync."}</p></div>}
      </div>
    </div>}
  </section>;
}

function Files({ files, shared }: { files: string[]; shared: Set<string> }) {
  if (!files.length) return <p className="mt-1 text-[12px] leading-[18px] text-caption">No changed files yet</p>;
  return <ul className="mt-1 space-y-0.5 break-all text-[12px] leading-[18px]">
    {files.slice(0, MAX_FILES).map((file) => shared.has(file)
      ? <li key={file} data-both className="flex items-center gap-1.5 text-text"><span className="size-1.5 shrink-0 rounded-full bg-waiting-stroke" aria-hidden />{file}<span className="rounded-full bg-waiting-fill px-1.5 text-[11px] text-secondary">both</span></li>
      : <li key={file} className="flex items-center gap-1.5 text-secondary"><span className="size-1.5 shrink-0 rounded-full bg-card-stroke" aria-hidden />{file}</li>)}
    {files.length > MAX_FILES && <li className="text-caption">and {files.length - MAX_FILES} more</li>}
  </ul>;
}

function WorkItem({ work, where, shared }: { work: CoworkWork; where: string; shared: Set<string> }) {
  return <div className="mt-3">
    <p className="flex items-center gap-2 text-[13px] font-medium leading-[18px] text-text"><span className="size-2 shrink-0 animate-pulse rounded-full bg-working" aria-hidden />{work.task}</p>
    <p className="mt-0.5 truncate pl-4 text-[11px] leading-[16px] text-caption" title={work.branch}>Task branch {where}</p>
    <div className="pl-4"><Files files={work.files} shared={shared} /></div>
  </div>;
}

function Branch({ branch, shared }: { branch: { name: string; files: string[] }; shared: Set<string> }) {
  return <div className="mt-3">
    <p className="flex flex-wrap items-center gap-1.5 text-[12px] leading-[18px] text-secondary"><GitBranch className="size-3.5 shrink-0" aria-hidden />GitHub
      <span className="rounded-full bg-chip px-2 py-0.5 font-medium text-text">{branch.name}</span>· {branch.files.length} {branch.files.length === 1 ? "file" : "files"}</p>
    <div className="pl-5"><Files files={branch.files} shared={shared} /></div>
  </div>;
}

function YouColumn({ me, name, shared }: { me: CoworkMe | null; name: string; shared: Set<string> }) {
  const empty = !me || (!me.work.length && !me.branches.length);
  return <div aria-label="You" className={COLUMN}>
    <p className="text-[11px] font-semibold uppercase tracking-wide text-caption">You</p>
    <p className="text-[14px] font-semibold leading-[20px] text-title">{me?.name ?? name}</p>
    {empty && <p className="mt-2 text-[12px] leading-[18px] text-secondary">Nothing shared yet. Running tasks and branches you push appear here.</p>}
    {me?.work.map((work) => <WorkItem key={`${work.branch}-${work.task}`} work={work} where="on this PC" shared={shared} />)}
    {me?.branches.map((branch) => <Branch key={branch.name} branch={branch} shared={shared} />)}
  </div>;
}

function FriendColumn({ friend, onRemove, busy }: { friend: CoworkFriend; onRemove: () => void; busy: boolean }) {
  const shared = new Set(friend.overlap);
  return <div aria-label={friend.name} className={cn(COLUMN, friend.overlap.length > 0 && "border-waiting-stroke")}>
    <div className="flex items-start justify-between gap-2">
      <div className="min-w-0"><p className="text-[11px] font-semibold uppercase tracking-wide text-caption">Friend</p>
        <p className="truncate text-[14px] font-semibold leading-[20px] text-title">{friend.name} <span className="text-[12px] font-normal text-secondary">· {friend.idle ? "idle" : friend.updatedAt ? `active ${timeAgo(friend.updatedAt)}` : "no status yet"}</span></p></div>
      <Pill className="max-sm:min-h-11" disabled={busy} onClick={onRemove}>Remove</Pill>
    </div>
    {!friend.idle && friend.work.map((work) => <WorkItem key={`${work.branch}-${work.task}`} work={work} where="on their PC" shared={shared} />)}
    {friend.branches.map((branch) => <Branch key={branch.name} branch={branch} shared={shared} />)}
    {(friend.idle || !friend.work.length) && !friend.branches.length && <p className="mt-2 text-[12px] leading-[18px] text-secondary">Not working on anything right now.</p>}
  </div>;
}
