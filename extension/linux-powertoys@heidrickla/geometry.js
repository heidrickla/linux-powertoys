// Use shared edge coordinates so adjacent slots agree even on odd-sized screens.
export const FULL = {x: 0, y: 0, width: 10000, height: 10000};

export function valid(zone) {
    if (!zone || typeof zone !== 'object')
        return false;
    const {x, y, width, height} = zone;
    return [x, y, width, height].every(Number.isSafeInteger) &&
        x >= 0 && y >= 0 && width >= 1000 && height >= 1000 &&
        x + width <= 10000 && y + height <= 10000;
}

export function frame(area, zone, gap) {
    if (!valid(zone) || !Number.isSafeInteger(gap) || gap < 0 || gap > 32)
        throw new Error('Invalid zone or spacing');
    const edge = (n, t) => {
        const [num, den] = t === 3333 ? [1, 3] : t === 6667 ? [2, 3] : [t, 10000];
        return gap + Math.round((n - gap) * num / den);
    };
    const x = t => area.x + edge(area.width, t);
    const y = t => area.y + edge(area.height, t);
    const left = x(zone.x);
    const top = y(zone.y);
    return {
        x: left, y: top,
        width: x(zone.x + zone.width) - left - gap,
        height: y(zone.y + zone.height) - top - gap,
    };
}

// Resolve the same physical pair for the overlay and for every move. Never
// send a stale shared canvas to one remaining input after a display change.
export function workArea(displays, target) {
    if (target?.right === undefined)
        return displays.find(d => d.connector === target?.connector);
    const [left, right] = displays;
    if (displays.length !== 2 || left.connector !== target.connector ||
        right.connector !== target.right || left.connector === right.connector ||
        left.x + left.width !== right.x)
        return null;
    const y = Math.max(left.y, right.y);
    const height = Math.min(left.y + left.height, right.y + right.height) - y;
    if (height < 144)
        return null;
    return {...left, y, height, width: left.width + right.width, right: right.connector};
}

function usable(screen, gap) {
    return Array.isArray(screen?.zones) && screen.zones.length > 0 &&
        screen.zones.length <= 9 && screen.zones.every(valid) &&
        Number.isSafeInteger(gap) && gap >= 0 && gap <= 32;
}

export function surfaces(plan, displays) {
    const span = plan?.span;
    if (typeof span?.right === 'string' && usable(span, plan.gap)) {
        const area = workArea(displays, span);
        if (area)
            return [{...area, zones: span.zones, gap: plan.gap}];
    }
    return displays.map((area, i) => ({...area, ...layoutFor(plan, area.connector, i)}));
}

function layoutFor(plan, connector, index) {
    const screen = Array.isArray(plan?.screens)
        ? plan.screens.find(s => s?.connector === connector) : null;
    if (usable(screen, plan?.gap))
        return {zones: screen.zones, gap: plan.gap};
    const gap = Number.isSafeInteger(plan?.gap) && plan.gap >= 0 && plan.gap <= 32 ? plan.gap : 10;
    if (index === 0)
        return {zones: [{...FULL, width: 6200},
            {x: 6200, y: 0, width: 3800, height: 5000},
            {x: 6200, y: 5000, width: 3800, height: 5000}], gap};
    return {zones: [{...FULL, width: 5000}, {...FULL, x: 5000, width: 5000}], gap};
}
