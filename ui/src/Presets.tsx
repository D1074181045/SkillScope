import { useState } from "react";
import { api, type Preset, type Skill } from "./api";
import { Icon, Tile } from "./icons";
import { type Actions, Confirm, matches } from "./ui";

interface Props extends Actions {
  presets: Preset[];
  skills: Skill[];
  /** 從其他頁面前往時，一開始要選取的 Preset。 */
  initial?: number;
}

export function Presets({ presets, skills, initial, run, busy }: Props) {
  const [selectedId, setSelectedId] = useState<number | "new" | undefined>(initial);
  const selected = selectedId === "new" ? undefined : (presets.find((preset) => preset.id === selectedId) ?? presets[0]);
  const creating = selectedId === "new" || !selected;
  return (
    <div className="page">
      <section className="list">
        <header>
          <h2>Preset</h2>
          <button className="primary" disabled={busy} onClick={() => setSelectedId("new")}>
            <Icon name="plus" />
            新增 Preset
          </button>
        </header>
        <ul>
          {presets.map((preset) => (
            <li key={preset.id}>
              <button aria-current={(!creating && preset === selected) || undefined} onClick={() => setSelectedId(preset.id)}>
                <Tile kind="preset" />
                <span className="label">
                  <strong>{preset.name}</strong>
                  <small>{preset.skills.length} 個 Skill</small>
                </span>
              </button>
            </li>
          ))}
        </ul>
        {presets.length === 0 && <p className="empty">把常用的 Skill 組成一組，就能在全域或專案頁一次加入或移除。</p>}
      </section>
      <section className="detail">
        <Editor key={creating ? "new" : selected.id} preset={creating ? undefined : selected} skills={skills} run={run} busy={busy} onSaved={setSelectedId} />
      </section>
    </div>
  );
}

function Editor({ preset, skills, run, busy, onSaved }: { preset?: Preset; skills: Skill[]; onSaved: (id?: number) => void } & Actions) {
  const [name, setName] = useState(preset?.name ?? "");
  const [members, setMembers] = useState(new Set(preset?.skills ?? []));
  const [query, setQuery] = useState("");
  const [deleting, setDeleting] = useState(false);
  const toggle = (id: number) => {
    const next = new Set(members);
    if (!next.delete(id)) next.add(id);
    setMembers(next);
  };
  const visible = skills.filter((skill) => matches(skill, query));
  const full = visible.length > 0 && visible.every((skill) => members.has(skill.id));
  const toggleAll = () => {
    const next = new Set(members);
    for (const { id } of visible) {
      if (full) next.delete(id);
      else next.add(id);
    }
    setMembers(next);
  };
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        void run(async () => {
          onSaved(await api.savePreset(preset?.id ?? null, name, [...members]));
          return "已儲存 Preset";
        });
      }}
    >
      <header className="heading">
        <Tile kind="preset" large />
        <div className="label">
          <h2>{preset ? preset.name : "新增 Preset"}</h2>
          <p>只是一份組合清單；改動內容不會影響已經加入的 Skill。</p>
        </div>
        {preset && (
          <button type="button" className="danger quiet" onClick={() => setDeleting(true)}>
            <Icon name="trash" />
            刪除
          </button>
        )}
      </header>
      <div className="fields">
        <label>
          名稱
          <input value={name} maxLength={40} required onChange={(event) => setName(event.target.value)} />
        </label>
        <div className="row spread">
          <h3>Skill（已選 {members.size} 個）</h3>
          <label className="check">
            <input type="checkbox" disabled={visible.length === 0} checked={full} onChange={toggleAll} />
            全選
          </label>
          <input type="search" aria-label="搜尋 Skill" placeholder="搜尋 Skill" value={query} onChange={(event) => setQuery(event.target.value)} />
        </div>
        <ul className="pick-list">
          {visible.map((skill) => (
            <li key={skill.id}>
              <label>
                <input type="checkbox" checked={members.has(skill.id)} onChange={() => toggle(skill.id)} />
                <div>
                  <strong>{skill.name}</strong>
                  <p>{skill.description}</p>
                </div>
              </label>
            </li>
          ))}
        </ul>
        {skills.length === 0 && <p className="empty">Skill 庫是空的，先到「Skill 庫」上傳。</p>}
      </div>
      <div className="apply-bar">
        <span />
        <button className="primary" disabled={busy || !name.trim()}>
          儲存
        </button>
      </div>
      {deleting && preset && (
        <Confirm
          title={`刪除「${preset.name}」？`}
          action="刪除"
          busy={busy}
          onClose={() => setDeleting(false)}
          onConfirm={() =>
            void run(async () => {
              await api.deletePreset(preset.id);
              onSaved(undefined);
            })
          }
        >
          <p>只刪除這份組合。Skill 庫與已經加入的 Skill 都不受影響。</p>
        </Confirm>
      )}
    </form>
  );
}
