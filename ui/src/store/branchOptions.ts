/**
 * 分支面板四类偏好的持久化 store（spec 4.4 · D187「分支面板选项菜单」；
 * DESIGN.md 2.4.1 分支面板）。
 *
 * 形状定义、读盘合并与点击语义真值表都在 lib/branchOptions.ts（Task 3 的纯逻辑
 * 模块，本 store 只负责两件纯逻辑模块不能做的事）：
 *
 * - 读盘：初值 = `normalizeBranchOptions(readJson(...))`，照 logStore loadOptions
 *   的姿势，损坏的存储值逐字段回默认（spec 4.4 / D128「损坏即提示重置」由设置
 *   文档独担，面板偏好静默回默认）。落盘键 `ai-git.branchOptions` 是**新键**，
 *   故意不塞进 `ai-git.logOptions`（spec 4.4：后者在 logStore 的三处 writeJson
 *   各自全量重写整包，混进去会让提交列表面板写掉分支偏好）。
 * - 落盘：`patch` 合并当前态 + 补丁、normalize 后再写**整包**，与读盘对称。
 *
 * detached 只读的前提在 store 门前（BranchOptionsMenuInput.readOnly 让菜单整窗
 * 置灰是 UI 面，spec 4.4 判断 4）：
 * storage.ts:40 对 detached 窗口的写入是 return 掉——但只靠那道门，UI 会当场
 * 打勾生效、重启全部蒸发，正是 Review Focus 4 禁止的失败形状。所以 `patch` 在
 * readOnly 时先早退、连 writeJson 都不发：detached 里菜单本就打不出勾，这里
 * 再把「看起来存下了」的路堵死。readOnly 随模块载入缓存（同 windowRole），窗口
 * 生命周期内不会翻转，视图订阅 one-shot 取初值即可。
 */
import { create } from 'zustand';

import {
  BRANCH_OPTIONS_KEY,
  normalizeBranchOptions,
  type BranchOptions,
} from '../lib/branchOptions';
import { readJson, writeJson } from '../lib/storage';
import { isDetachedWindow } from '../lib/windowRole';

interface BranchOptionsState {
  /** 当前生效的面板偏好（初始/合并后永远是一整包）。 */
  options: BranchOptions;
  /** detached 只读：写入会静默蒸发，菜单置灰 + hint（spec 4.4 判断 4）。 */
  readOnly: boolean;
  /** 合并补丁、落整包；readOnly 时在 writeJson 之前早退。 */
  patch: (patch: Partial<BranchOptions>) => void;
}

export const useBranchOptions = create<BranchOptionsState>((set, get) => ({
  options: normalizeBranchOptions(readJson<Partial<BranchOptions>>(BRANCH_OPTIONS_KEY, {})),
  readOnly: isDetachedWindow(),

  patch: (patch) => {
    if (get().readOnly) return;
    const options = normalizeBranchOptions({ ...get().options, ...patch });
    set({ options });
    writeJson(BRANCH_OPTIONS_KEY, options);
  },
}));
