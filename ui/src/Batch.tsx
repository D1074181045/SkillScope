import { useState } from "react";
import { type Agent, api, type Preset, type Project, type Skill } from "./api";
import { Names } from "./selection";
import { type Actions, Modal } from "./ui";
import { AgentTargets, defaultTargets, usableAgents } from "./Workspace";

/** 把庫中選取的 Skill 加入全域或一個專案。 */
export function SendDialog(props: {
  skills: Skill[];
  projects: Project[];
  agents: Agent[];
  busy: boolean;
  onClose: () => void;
  onAdd: (project: Project, agents: string[]) => void;
}) {
  const places = props.projects.filter((project) => project.exists);
  const [placeId, setPlaceId] = useState(places[0]?.id);
  const place = places.find((project) => project.id === placeId);
  const [chosen, setChosen] = useState<Set<string>>();
  const usable = place ? usableAgents(props.agents, place.global) : [];
  const targets = chosen ?? (place ? defaultTargets(place, usable) : new Set<string>());
  return (
    <Modal
      title={`加入 ${props.skills.length} 個 Skill`}
      onClose={props.onClose}
      footer={
        <>
          <button onClick={props.onClose}>取消</button>
          <button className="primary" disabled={props.busy || !place || targets.size === 0} onClick={() => place && props.onAdd(place, [...targets])}>
            加入
          </button>
        </>
      }
    >
      <label className="field">
        加入到
        <select
          value={placeId}
          onChange={(event) => {
            setPlaceId(Number(event.target.value));
            setChosen(undefined);
          }}
        >
          {places.map((project) => (
            <option key={project.id} value={project.id}>
              {project.global ? "全域（對所有專案生效）" : project.name}
            </option>
          ))}
        </select>
      </label>
      {place && <AgentTargets global={place.global} agents={usable} targets={targets} onChange={setChosen} />}
      <Names skills={props.skills} />
    </Modal>
  );
}

/** 把庫中選取的 Skill 併入現有的 Preset，或存成新的。 */
export function PresetDialog({ skills, presets, run, busy, onClose }: { skills: Skill[]; presets: Preset[]; onClose: () => void } & Actions) {
  const [id, setId] = useState(presets[0]?.id ?? 0);
  const [name, setName] = useState("");
  const preset = presets.find((item) => item.id === id);
  const save = () =>
    run(async () => {
      const members = new Set([...(preset?.skills ?? []), ...skills.map((skill) => skill.id)]);
      await api.savePreset(preset?.id ?? null, preset?.name ?? name, [...members]);
      onClose();
      return `已加入 Preset「${preset?.name ?? name.trim()}」`;
    });
  return (
    <Modal
      title={`把 ${skills.length} 個 Skill 加入 Preset`}
      onClose={onClose}
      footer={
        <>
          <button onClick={onClose}>取消</button>
          <button className="primary" disabled={busy || (!preset && !name.trim())} onClick={() => void save()}>
            加入
          </button>
        </>
      }
    >
      <label className="field">
        Preset
        <select value={id} onChange={(event) => setId(Number(event.target.value))}>
          {presets.map((item) => (
            <option key={item.id} value={item.id}>
              {item.name}（{item.skills.length} 個）
            </option>
          ))}
          <option value={0}>新增 Preset…</option>
        </select>
      </label>
      {!preset && (
        <label className="field">
          名稱
          <input value={name} maxLength={40} onChange={(event) => setName(event.target.value)} />
        </label>
      )}
      <Names skills={skills} />
    </Modal>
  );
}
