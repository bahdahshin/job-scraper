import { Head, Link } from '@inertiajs/react';
import { useEffect, useRef } from 'react';
import { CartesianGrid, Legend, Line, LineChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts';

type Company = 'anthropic' | 'apple' | 'google' | 'nvidia' | 'openai';

interface Point {
    years: number;
    jobs: number;
    median_min: number;
    median_max: number;
}

interface PostingMonth {
    month: string;
    jobs: number;
}

interface Filters {
    company: Company | null;
    minJobs: number;
    month: string | null;
}

interface Props extends Filters {
    points: Point[];
    months: PostingMonth[];
}

const companies: { value: Company | null; label: string }[] = [
    { value: null, label: 'All' },
    { value: 'anthropic', label: 'Anthropic' },
    { value: 'apple', label: 'Apple' },
    { value: 'google', label: 'Google' },
    { value: 'nvidia', label: 'NVIDIA' },
    { value: 'openai', label: 'OpenAI' },
];

const usd = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD', maximumFractionDigits: 0 });
const usdShort = (value: number) => `$${Math.round(value / 1000)}k`;

const monthLabel = new Intl.DateTimeFormat('en-US', { month: 'short', year: 'numeric', timeZone: 'UTC' });
const formatMonth = (month: string) => {
    const date = new Date(`${month}-01T00:00:00Z`);
    return Number.isNaN(date.getTime()) ? month : monthLabel.format(date);
};

function query({ company, minJobs, month }: Filters) {
    return {
        ...(company ? { company } : {}),
        ...(minJobs !== 5 ? { min_jobs: minJobs } : {}),
        ...(month ? { month } : {}),
    };
}

export default function Dashboard({ points, months, company, minJobs, month }: Props) {
    const filters = { company, minJobs, month };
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
                            {totalJobs.toLocaleString()} scraped US job postings
                            {month ? ` dated ${formatMonth(month)}` : ''}. Hourly roles and non-dollar pay are excluded.
                        </p>
                    </header>

                    <div className="flex flex-wrap items-center gap-4 text-sm">
                        <nav className="flex gap-1 rounded-lg bg-black/5 p-1 dark:bg-white/10">
                            {companies.map((option) => (
                                <Link
                                    key={option.label}
                                    href="/"
                                    data={query({ ...filters, company: option.value })}
                                    preserveScroll
                                    className={`rounded-md px-3 py-1 ${
                                        option.value === company
                                            ? 'bg-white font-medium shadow-sm dark:bg-[#161615]'
                                            : 'text-[#706f6c] hover:text-black dark:text-[#A1A09A] dark:hover:text-white'
                                    }`}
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

                    <MonthScroller months={months} filters={filters} />

                    <section className="rounded-lg bg-white p-4 shadow-[inset_0px_0px_0px_1px_rgba(26,26,0,0.16)] dark:bg-[#161615] dark:shadow-[inset_0px_0px_0px_1px_#fffaed2d]">
                        {points.length === 0 ? (
                            <p className="py-24 text-center text-sm text-[#706f6c]">
                                {month
                                    ? `No postings with both experience and pay in ${formatMonth(month)}.`
                                    : 'No postings with both experience and pay yet.'}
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

function MonthScroller({ months, filters }: { months: PostingMonth[]; filters: Filters }) {
    const scroller = useRef<HTMLDivElement>(null);
    const selected = filters.month;
    const index = months.findIndex((option) => option.month === selected);
    const previous = index > 0 ? months[index - 1].month : null;
    const next = index === -1 ? null : (months[index + 1]?.month ?? null);

    useEffect(() => {
        scroller.current
            ?.querySelector('[aria-current="true"]')
            ?.scrollIntoView({ block: 'nearest', inline: 'center' });
    }, [selected]);

    if (months.length === 0) {
        return null;
    }

    const pill = (active: boolean) =>
        `flex shrink-0 flex-col items-center rounded-md px-3 py-1.5 leading-tight ${
            active
                ? 'bg-white font-medium shadow-sm dark:bg-[#161615]'
                : 'text-[#706f6c] hover:text-black dark:text-[#A1A09A] dark:hover:text-white'
        }`;
    const arrow = 'shrink-0 rounded-md px-2 py-1 text-[#706f6c] hover:text-black dark:text-[#A1A09A] dark:hover:text-white';

    return (
        <div className="flex items-center gap-1 rounded-lg bg-black/5 p-1 text-sm dark:bg-white/10">
            {previous ? (
                <Link href="/" data={query({ ...filters, month: previous })} preserveScroll className={arrow} aria-label="Previous month">
                    ‹
                </Link>
            ) : (
                <span className={`${arrow} opacity-30`}>‹</span>
            )}

            <div ref={scroller} className="flex flex-1 gap-1 overflow-x-auto scroll-smooth [scrollbar-width:thin]">
                <Link
                    href="/"
                    data={query({ ...filters, month: null })}
                    preserveScroll
                    aria-current={selected === null}
                    className={pill(selected === null)}
                >
                    <span>All months</span>
                    <span className="text-xs opacity-70">
                        {months.reduce((sum, option) => sum + option.jobs, 0).toLocaleString()}
                    </span>
                </Link>
                {months.map((option) => (
                    <Link
                        key={option.month}
                        href="/"
                        data={query({ ...filters, month: option.month })}
                        preserveScroll
                        aria-current={option.month === selected}
                        className={pill(option.month === selected)}
                    >
                        <span className="whitespace-nowrap">{formatMonth(option.month)}</span>
                        <span className="text-xs opacity-70">{option.jobs.toLocaleString()}</span>
                    </Link>
                ))}
            </div>

            {next ? (
                <Link href="/" data={query({ ...filters, month: next })} preserveScroll className={arrow} aria-label="Next month">
                    ›
                </Link>
            ) : (
                <span className={`${arrow} opacity-30`}>›</span>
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
