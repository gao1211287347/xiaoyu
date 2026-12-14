//! 网格 A*（自动寻路用）。
//!
//! 为什么需要：原来「自动前往」只是"朝目标直线走 + 卡住 1.2 秒就放弃"，
//! 玩家反馈**会卡在墙上**（房屋、洞口、栅栏都是挡路的）。这里用 A* 在
//! **可走格**上规划路径，再让角色沿路点走。
//!
//! 设计取舍：
//! - **纯函数**：把"某格能不能走"作为入参传进来，所以可以脱离世界单测（见文末）。
//! - 8 邻接 + **拐角检查**（斜穿两堵墙的缝不许走），否则会卡在"对角贴边"。
//! - 节点上限 `max_nodes`：目标不可达时不至于把整张地图展开（每帧都要跟路，不能卡）。
//! - 返回**不含起点**的格子序列；起点==终点给空路径。

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// 一格的坐标（世界格号，非像素）。
pub type Cell = (i32, i32);

/// A* 最大展开节点数（够绕开一栋房子，又不会在全图上跑满）
pub const MAX_NODES: usize = 6000;

/// 估算代价：8 邻接用 octile 距离（可采信且 admissible）。
fn heuristic(a: Cell, b: Cell) -> i32 {
    let dx = (a.0 - b.0).abs();
    let dz = (a.1 - b.1).abs();
    // 10 / 14 近似 √2，整数运算
    10 * (dx + dz) - 6 * dx.min(dz)
}

/// 走一格可走否 + 斜走时不许"贴着拐角穿缝"。
fn step_ok(walk: &impl Fn(i32, i32) -> bool, from: Cell, to: Cell) -> bool {
    if !walk(to.0, to.1) {
        return false;
    }
    let (dx, dz) = (to.0 - from.0, to.1 - from.1);
    if dx != 0 && dz != 0 {
        // 斜向：两个正交点都必须可走，否则就是"从墙角缝里挤过去"
        if !walk(from.0 + dx, from.1) || !walk(from.0, from.1 + dz) {
            return false;
        }
    }
    true
}

const DIRS: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];

/// 规划路径：返回**不含起点**的格子序列（`None` = 不可达 / 超出节点上限）。
pub fn find_path(
    walk: impl Fn(i32, i32) -> bool,
    from: Cell,
    to: Cell,
    max_nodes: usize,
) -> Option<Vec<Cell>> {
    if from == to {
        return Some(Vec::new());
    }
    if !walk(to.0, to.1) {
        // 目标格本身走不进去：退一步，试着走到它旁边（常见于"点了一个门框"）
        return None;
    }
    let mut open: BinaryHeap<Reverse<(i32, i32, Cell)>> = BinaryHeap::new();
    let mut g: HashMap<Cell, i32> = HashMap::new();
    let mut came: HashMap<Cell, Cell> = HashMap::new();
    g.insert(from, 0);
    open.push(Reverse((heuristic(from, to), 0, from)));
    let mut expanded = 0usize;

    while let Some(Reverse((_, cost, cur))) = open.pop() {
        if cur == to {
            let mut path = vec![cur];
            let mut n = cur;
            while let Some(prev) = came.get(&n) {
                if *prev == from {
                    break;
                }
                path.push(*prev);
                n = *prev;
            }
            path.reverse();
            return Some(path);
        }
        if cost > *g.get(&cur).unwrap_or(&i32::MAX) {
            continue;
        }
        expanded += 1;
        if expanded > max_nodes {
            return None;
        }
        for (dx, dz) in DIRS {
            let nx = (cur.0 + dx, cur.1 + dz);
            if !step_ok(&walk, cur, nx) {
                continue;
            }
            let step = if dx != 0 && dz != 0 { 14 } else { 10 };
            let nc = cost + step;
            if nc < *g.get(&nx).unwrap_or(&i32::MAX) {
                g.insert(nx, nc);
                came.insert(nx, cur);
                open.push(Reverse((nc + heuristic(nx, to), nc, nx)));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用 ASCII 画地图：`#` 挡路，其它可走
    fn grid<'a>(rows: &'a [&'a str]) -> impl Fn(i32, i32) -> bool + 'a {
        move |x, y| {
            let (x, y) = (x as usize, y as usize);
            rows.get(y).and_then(|r| r.as_bytes().get(x)).map(|c| *c != b'#').unwrap_or(false)
        }
    }

    #[test]
    fn straight_line_when_clear() {
        let w = grid(&["....", "....", "...."]);
        let p = find_path(&w, (0, 0), (3, 0), MAX_NODES).expect("空地必须能规划");
        assert_eq!(p.last(), Some(&(3, 0)), "终点不对：{p:?}");
        assert_eq!(p.len(), 3, "3 格直线应该 3 步：{p:?}");
    }

    /// 核心用例：中间一堵墙，必须绕过去（原来就是卡在这里）
    #[test]
    fn routes_around_a_wall() {
        let w = grid(&[
            ".....",
            ".###.",
            ".#.#.",
            ".###.",
            ".....",
        ]);
        let p = find_path(&w, (0, 0), (4, 4), MAX_NODES).expect("应该绕得过去");
        assert_eq!(p.last(), Some(&(4, 4)));
        // 路径上每一步都必须是可走格（不许穿墙）
        for c in &p {
            assert!(w(c.0, c.1), "路径穿了墙：{c:?}");
        }
        assert!(p.len() < 20, "绕行不该绕太远：{} 步", p.len());
    }

    /// 完全封死 → 不可达（不能无限展开）
    #[test]
    fn enclosed_target_is_unreachable() {
        let w = grid(&[
            ".....",
            ".###.",
            ".#.#.",
            ".###.",
            ".....",
        ]);
        assert!(find_path(&w, (0, 0), (2, 2), MAX_NODES).is_none(), "封闭格应判不可达");
    }

    /// 斜着穿过两堵墙之间的缝要被禁止（否则会"贴角卡住"）
    #[test]
    fn diagonal_corner_cut_is_blocked() {
        let w = grid(&[".#", "#."]);
        // 从 (0,0) 到 (1,1)：两个正交点都是墙 → 不许斜穿
        assert!(find_path(&w, (0, 0), (1, 1), MAX_NODES).is_none(), "不该允许切角");
    }

    /// 节点上限生效：给一张大空地一个大目标，限制 5 个节点
    #[test]
    fn respects_node_cap() {
        let w = |_: i32, _: i32| true;
        let p = find_path(&w, (0, 0), (500, 500), 5);
        assert!(p.is_none(), "节点上限 5 时不该规划出 500 格的路径");
    }

    /// 起点==终点：空路径（调用方就不该开始走）
    #[test]
    fn same_cell_is_empty_path() {
        let w = |_: i32, _: i32| true;
        assert_eq!(find_path(&w, (3, 3), (3, 3), MAX_NODES), Some(Vec::new()));
    }
}
