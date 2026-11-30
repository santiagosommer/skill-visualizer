# Internal API contract

All endpoints return JSON. Errors return {error: string, code?: string} with HTTP status. IDs are opaque. Content is never executed by the app.

GET /api/overview -> {skills: Skill[], instructions: Instruction[], projects: Project[], archives: Archive[], warnings: string[]}

Skill: {id,name,description,path,source,scope:'personal'|'project'|'plugin'|'system',projectId?:string,writable:boolean,locations:string[],category:string,tags:string[],favorite:boolean,content:string,hash:string}

Instruction: {id,name,path,scope:'global'|'project',projectId?:string,writable:boolean,locations:string[],client:string}

Project: {id,name,path}. Archive: {id,name,originalPath,retiredAt,locations:string[]}

GET /api/detail?id=... -> {item: Skill|Instruction, files: {path:string,size:number}[], similarities: {id,name,reason,score}[]}

GET /api/file?id=...&file=SKILL.md -> {content:string,version:string,path:string}

GET /api/history?id=...&file=... -> {revisions:{id,createdAt,content}[]}

POST /api/save {id,file,content,version} -> same as file. On external change: HTTP 409 with {error,code:'CONFLICT',current:{content,version,path}}.

POST /api/metadata {id,category,tags,favorite} -> {ok:true}

POST /api/create-skill {name,description,body,target:'shared'|'codex'|'claude'} -> {id}

POST /api/copy-skill {id,name,target} -> {id}

POST /api/retire {id} -> {id:archiveId}

POST /api/restore-skill {archiveId} -> {id:skillId}

POST /api/restore-file {id,file,revision,version} -> same as file

POST /api/projects {path} -> Project

POST /api/create-instruction {scope:'global'|'project',client:'codex'|'claude',projectId?:string,directory?:string,content:string} -> {id}. directory is relative to project root. Global uses ~/.codex/AGENTS.md or ~/.claude/CLAUDE.md; project uses AGENTS.md or CLAUDE.md. Never overwrite existing.

Service export: async createStore({homeDir,dataDir}) returns {overview,detail(id),readFile(id,file),history(id,file),saveFile(payload),metadata(payload),createSkill(payload),copySkill(payload),retireSkill(payload),restoreSkill(payload),restoreFile(payload),addProject(payload),createInstruction(payload)}. Error.status and Error.code propagate. Error.current optional.

UI renders Markdown safely, no HTML injection. Show review before write. Shared realpaths are one item with locations. Plugins and synced/system sources are read-only; personal copy is allowed. Project edits affect original repo files, without commits. Instruction hierarchy is a file map, not proof of client runtime loading.
