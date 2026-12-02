"""Display scores and ranks for the daily, weekly, and all-time leaderboards."""

from datetime import timedelta
from heapq import nsmallest

from core.models import ImmaculateGridInfinitePlay, ImmaculateGridPlay
from core.utils.immaculate_grid.boards import WRONG_GUESS_PENALTY, GUESS_LIMIT


def player_name(user):
    if user.grid_incognito_key:
        return "Incognito"
    name = user.get_full_name().strip()
    if name:
        return name
    return user.get_username() if "@" not in user.get_username() else f"Player {user.pk}"


def solved_guesses(guesses):
    return {item["cell"]: item for item in guesses if item["score"] is not None}


def score_breakdown(guesses):
    filled = solved_guesses(guesses)
    scores = [item["score"] for item in filled.values() if item["score"] > 0]
    rarity = sum(scores)
    penalty = sum(item["score"] is None for item in guesses) * WRONG_GUESS_PENALTY
    return {
        "attempts": sum(item["score"] != 0 for item in guesses),
        "finished": len(filled) == GUESS_LIMIT,
        "rarity": rarity,
        "penalty": penalty,
        "best": max(scores, default=None),
        "worst": min(scores, default=None),
        "score": rarity - penalty,
    }


def week_start(day):
    return day - timedelta(days=day.weekday())


def _rank(entries, viewer_id):
    ordered = sorted(entries.values(), key=lambda row: (-row["score"], row["name"].casefold(), row["id"]))
    previous_score = None
    rank = 0
    for index, row in enumerate(ordered, 1):
        if previous_score != row["score"]:
            rank = index
            previous_score = row["score"]
        row.update(rank=rank, is_viewer=row["id"] == viewer_id)
    return ordered


def rankings(day, viewer_id):
    monday = week_start(day)
    week_days = [monday + timedelta(days=offset) for offset in range(day.weekday() + 1)]
    plays = ImmaculateGridPlay.objects.filter(
        board__date__range=(monday, day), board__replaced_at__isnull=True,
    ).select_related("user", "board").only(
        "guesses", "user__username", "user__first_name", "user__last_name", "user__grid_incognito_key", "board__date",
    )
    today, week = {}, {}
    for play in plays.iterator():
        if not play.guesses:
            continue
        breakdown = score_breakdown(play.guesses)
        player = {
            "name": player_name(play.user), "id": play.user_id,
            "board_key": play.user.grid_incognito_key or str(play.user_id),
        }
        total = week.setdefault(play.user_id, {**player, "score": 0, "daily_scores": {}})
        total["score"] += breakdown["score"]
        total["daily_scores"][play.board.date] = breakdown
        if play.board.date == day:
            today[play.user_id] = {**player, **breakdown}
    for entry in week.values():
        scores = entry["daily_scores"]
        entry["daily_scores"] = [(score_day, scores.get(score_day)) for score_day in week_days]
    return _rank(today, viewer_id), _rank(week, viewer_id), week_days


def all_time_rankings(day, viewer_id):
    """Return the ten highest individual completed daily games."""
    plays = ImmaculateGridPlay.objects.filter(
        board__date__lte=day, board__replaced_at__isnull=True,
    ).select_related("user", "board").only(
        "guesses", "user__username", "user__first_name", "user__last_name", "user__grid_incognito_key", "board__date",
    )

    def completed_scores():
        for play in plays.iterator():
            if len(solved_guesses(play.guesses)) == GUESS_LIMIT:
                yield {
                    "id": play.user_id,
                    "name": player_name(play.user),
                    "day": play.board.date,
                    "score": score_breakdown(play.guesses)["score"],
                }

    entries = nsmallest(10, completed_scores(), key=lambda row: (
        -row["score"], row["name"].casefold(), row["id"], row["day"],
    ))
    return _rank(dict(enumerate(entries)), viewer_id)


def career_rankings(day, viewer_id):
    """Rank named players across all daily grids with recorded guesses."""
    entries = {}
    plays = ImmaculateGridPlay.objects.filter(
        board__date__lte=day, board__replaced_at__isnull=True,
        user__grid_incognito_key__isnull=True,
    ).select_related("user").iterator()
    for play in plays:
        if not play.guesses:
            continue
        entry = entries.setdefault(play.user_id, {
            "id": play.user_id, "name": player_name(play.user), "score": 0, "games": 0,
        })
        entry["score"] += score_breakdown(play.guesses)["score"]
        entry["games"] += 1
    totals = _rank(entries, viewer_id)
    averages = _rank({key: {**entry, "score": entry["score"] / entry["games"]}
                      for key, entry in entries.items()}, viewer_id)
    return totals, averages


def infinite_rankings(viewer_id):
    entries = {}
    for play in ImmaculateGridInfinitePlay.objects.select_related("user").iterator():
        breakdown = score_breakdown(play.guesses)
        if not breakdown["finished"]:
            continue
        entries[play.pk] = {
            "id": play.user_id, "name": player_name(play.user),
            "share_key": play.share_key, "day": play.completed_at.date(), **breakdown,
        }
    return _rank(entries, viewer_id)[:10]
