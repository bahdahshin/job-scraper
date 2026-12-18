import { Head, Link } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';
import { CartesianGrid, Legend, Line, LineChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts';

type Company = 'amazon' | 'anthropic' | 'apple' | 'google' | 'microsoft' | 'netflix' | 'nvidia' | 'openai';
type Category = 'big_tech';

interface Point {
    years: number;
    jobs: number;
    median_min: number;
    median_max: number;
}

interface Filters {
    company: Company | null;
    category: Category | null;
    minJobs: number;
}

interface Props extends Filters {
    points: Point[];
}

const bigTech: { value: Company; label: string }[] = [
    { value: 'amazon', label: 'Amazon' },
    { value: 'apple', label: 'Apple' },
    { value: 'google', label: 'Google' },
    { value: 'microsoft', label: 'Microsoft' },
    { value: 'netflix', label: 'Netflix' },
    { value: 'nvidia', label: 'NVIDIA' },
];

const otherCompanies: { value: Company; label: string }[] = [
    { value: 'anthropic', label: 'Anthropic' },
    { value: 'openai', label: 'OpenAI' },
];

const pill = (active: boolean) =>
    `rounded-md px-3 py-1 ${
        active
            ? 'bg-white font-medium shadow-sm dark:bg-[#161615]'
            : 'text-[#706f6c] hover:text-black dark:text-[#A1A09A] dark:hover:text-white'
    }`;

const usd = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD', maximumFractionDigits: 0 });
const usdShort = (value: number) => `$${Math.round(value / 1000)}k`;

function query({ company, category, minJobs }: Filters) {
    return {
        ...(company ? { company } : {}),
        ...(category ? { category } : {}),
        ...(minJobs !== 5 ? { min_jobs: minJobs } : {}),
    };
}

export default function Dashboard({ points, company, category, minJobs }: Props) {
    const filters = { company, category, minJobs };
    const totalJobs = points.reduce((sum, point) => sum + point.jobs, 0);
    const payCeiling = Math.ceil(Math.max(0, ...points.map((point) => point.median_max)) / 50000) * 50000;
    const payTicks = Array.from({ length: payCeiling / 50000 + 1 }, (_, i) => i * 50000);

    return (
        <>
            <Head title="Experience vs. compensation" />

            <div className="min-h-screen bg-[#FDFDFC] p-6 text-[#1b1b18] lg:p-10 dark:bg-[#0a0a0a] dark:text-[#EDEDEC]">
                <main className="mx-auto flex max-w-5xl flex-col gap-6">
                    <header className="flex flex-col gap-1">
                        <h1 className="text-2xl font-semibold">Experience vs. compensation</h1>
                        <p className="text-sm text-[#706f6c] dark:text-[#A1A09A]">
                            Median advertised base pay range by required years of experience, from{' '}
                            {totalJobs.toLocaleString()} scraped US job postings. Hourly roles and non-dollar pay are excluded.
                        </p>
                    </header>

                    <div className="flex flex-wrap items-center gap-4 text-sm">
                        <nav className="flex flex-wrap gap-1 rounded-lg bg-black/5 p-1 dark:bg-white/10">
                            <Link
                                href="/"
                                data={query({ company: null, category: null, minJobs })}
                                preserveScroll
                                className={pill(company === null && category === null)}
                            >
                                All
                            </Link>
                            <BigTechMenu filters={filters} />
                            {otherCompanies.map((option) => (
                                <Link
                                    key={option.value}
                                    href="/"
                                    data={query({ company: option.value, category: null, minJobs })}
                                    preserveScroll
                                    className={pill(option.value === company)}
                                >
                                    {option.label}
                                </Link>
                            ))}
                        </nav>

                        <Link
                            href="/"
                            data={query({ ...filters, minJobs: minJobs === 1 ? 5 : 1 })}
                            preserveScroll
                            className="text-[#706f6c] underline underline-offset-4 hover:text-black dark:text-[#A1A09A] dark:hover:text-white"
                        >
                            {minJobs === 1
                                ? 'Hide years with fewer than 5 postings'
                                : 'Show years with fewer than 5 postings'}
                        </Link>
                    </div>

                    <section className="rounded-lg bg-white p-4 shadow-[inset_0px_0px_0px_1px_rgba(26,26,0,0.16)] dark:bg-[#161615] dark:shadow-[inset_0px_0px_0px_1px_#fffaed2d]">
                        {points.length === 0 ? (
                            <p className="py-24 text-center text-sm text-[#706f6c]">
                                No postings with both experience and pay yet.
                            </p>
                        ) : (
                            <ResponsiveContainer width="100%" height={440}>
                                <LineChart data={points} margin={{ top: 16, right: 24, bottom: 24, left: 16 }}>
                                    <CartesianGrid strokeDasharray="3 3" stroke="currentColor" strokeOpacity={0.12} />
                                    <XAxis
                                        dataKey="years"
                                        type="number"
                                        domain={['dataMin', 'dataMax']}
                                        ticks={points.map((point) => point.years)}
                                        allowDecimals={false}
                                        tick={{ fill: 'currentColor', fontSize: 12 }}
                                        label={{
                                            value: 'Years of experience required',
                                            position: 'bottom',
                                            offset: 4,
                                            fill: 'currentColor',
                                            fontSize: 12,
                                        }}
                                    />
                                    <YAxis
                                        domain={[0, payCeiling]}
                                        ticks={payTicks}
                                        tickFormatter={usdShort}
                                        width={64}
                                        tick={{ fill: 'currentColor', fontSize: 12 }}
                                        label={{
                                            value: 'Base pay (USD)',
                                            angle: -90,
                                            position: 'insideLeft',
                                            fill: 'currentColor',
                                            fontSize: 12,
                                        }}
                                    />
                                    <Tooltip content={<PointTooltip />} />
                                    <Legend verticalAlign="top" height={32} />
                                    <Line
                                        type="monotone"
                                        dataKey="median_max"
                                        name="Max (median)"
                                        isAnimationActive={false}
                                        stroke="#F53003"
                                        strokeWidth={2}
                                        dot={{ r: 3 }}
                                    />
                                    <Line
                                        type="monotone"
                                        dataKey="median_min"
                                        name="Min (median)"
                                        isAnimationActive={false}
                                        stroke="#2563eb"
                                        strokeWidth={2}
                                        dot={{ r: 3 }}
                                    />
                                </LineChart>
                            </ResponsiveContainer>
                        )}
                    </section>
                </main>
            </div>
        </>
    );
}

function BigTechMenu({ filters }: { filters: Filters }) {
    const [open, setOpen] = useState(false);
    const menu = useRef<HTMLDivElement>(null);
    const selected = bigTech.find((option) => option.value === filters.company);
    const active = selected !== undefined || (filters.company === null && filters.category === 'big_tech');

    useEffect(() => {
        if (!open) {
            return;
        }
        const close = (event: MouseEvent | KeyboardEvent) => {
            if (event instanceof KeyboardEvent ? event.key === 'Escape' : !menu.current?.contains(event.target as Node)) {
                setOpen(false);
            }
        };
        document.addEventListener('mousedown', close);
        document.addEventListener('keydown', close);
        return () => {
            document.removeEventListener('mousedown', close);
            document.removeEventListener('keydown', close);
        };
    }, [open]);

    const item = (current: boolean) =>
        `block px-3 py-1.5 whitespace-nowrap hover:bg-black/5 dark:hover:bg-white/10 ${current ? 'font-medium' : ''}`;
    const choose = { href: '/', preserveScroll: true, onClick: () => setOpen(false) };

    return (
        <div ref={menu} className="relative">
            <button
                type="button"
                aria-haspopup="menu"
                aria-expanded={open}
                onClick={() => setOpen(!open)}
                className={`${pill(active)} flex items-center gap-1`}
            >
                {selected ? `Big Tech: ${selected.label}` : 'Big Tech'}
                <span aria-hidden className={`text-xs transition-transform ${open ? 'rotate-180' : ''}`}>
                    ▾
                </span>
            </button>
            {open && (
                <div
                    role="menu"
                    className="absolute left-0 z-10 mt-1 min-w-44 overflow-hidden rounded-md bg-white py-1 shadow-lg ring-1 ring-black/10 dark:bg-[#1f1f1d] dark:ring-white/10"
                >
                    <Link
                        {...choose}
                        role="menuitem"
                        data={query({ company: null, category: 'big_tech', minJobs: filters.minJobs })}
                        className={item(active && !selected)}
                    >
                        All big tech
                    </Link>
                    <div className="my-1 border-t border-black/10 dark:border-white/10" />
                    {bigTech.map((option) => (
                        <Link
                            {...choose}
                            key={option.value}
                            role="menuitem"
                            data={query({ company: option.value, category: 'big_tech', minJobs: filters.minJobs })}
                            className={item(option.value === filters.company)}
                        >
                            {option.label}
                        </Link>
                    ))}
                </div>
            )}
        </div>
    );
}

function PointTooltip({ active, payload }: { active?: boolean; payload?: { payload: Point }[] }) {
    if (!active || !payload?.length) {
        return null;
    }

    const point = payload[0].payload;

    return (
        <div className="rounded-md bg-white px-3 py-2 text-xs shadow-md dark:bg-[#1f1f1d]">
            <p className="mb-1 font-medium">
                {point.years} {point.years === 1 ? 'year' : 'years'} · {point.jobs.toLocaleString()} postings
            </p>
            <p className="text-[#F53003]">Max: {usd.format(point.median_max)}</p>
            <p className="text-[#2563eb]">Min: {usd.format(point.median_min)}</p>
        </div>
    );
}
