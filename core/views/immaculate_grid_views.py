import logging
from datetime import date
from uuid import uuid4

from django import forms
from django.contrib import messages
from django.contrib.auth.decorators import login_required
from django.db.models import Case, Q, Value, When
from django.db.models.functions import Concat, Lower, Trim
from django.http import Http404, HttpResponseBadRequest, HttpResponseForbidden, JsonResponse
from django.shortcuts import get_object_or_404, redirect, render
from django.urls import reverse
from django.views.decorators.cache import never_cache
from django.views.decorators.http import require_GET, require_http_methods, require_POST

from core.models import Debater, ImmaculateGridBoard, ImmaculateGridInfinitePlay, ImmaculateGridPlay, User
from core.utils.debater_aliases import load_linked_debater_ids
from core.utils.immaculate_grid.boards import (
    GRID_WIDTH, GUESS_LIMIT, NoCompatibleBoard, build_board, clues_visible, daily_board, game_date,
)
from core.utils.immaculate_grid.catalog import load_catalog, person_key
from core.utils.immaculate_grid.leaderboard import (
    all_time_rankings, career_rankings, infinite_rankings, player_name, rankings, score_breakdown, solved_guesses, week_start,
)
from core.utils.immaculate_grid.near_misses import shortfall, threshold_for_clue
from core.utils.immaculate_grid.rarities import RARITY_TIERS, rarity_tier

logger = logging.getLogger(__name__)
GRID_URL = "core:immaculate_grid"
INFINITE_URL = "core:immaculate_grid_infinite"
PRACTICE_SESSION_KEY = "immaculate_grid_practice"


class GuessForm(forms.Form):
    day = forms.DateField(input_formats=["%Y-%m-%d"])
    board = forms.IntegerField(min_value=1)
    cell = forms.IntegerField(min_value=0, max_value=GUESS_LIMIT - 1)
    attempts = forms.IntegerField(min_value=0)
    debater = forms.ModelChoiceField(queryset=Debater.objects.all(), required=False)
    give_up = forms.CharField(required=False)

    def clean(self):
        data = super().clean()
        if data.get("give_up") != "1" and not data.get("debater") and not self.has_error("debater"):
            self.add_error("debater", forms.ValidationError("Select a debater."))
        return data


class AnswerReviewForm(forms.Form):
    day = forms.DateField(input_formats=["%Y-%m-%d"])
    board = forms.IntegerField(min_value=1)
    cell = forms.IntegerField(min_value=0, max_value=GUESS_LIMIT - 1)


def _misses_by_cell(guesses):
    misses = {}
    for guess in guesses:
        if guess["score"] is None:
            misses.setdefault(guess["cell"], []).append(guess)
    return misses


def _miss_names(misses):
    return {cell: [guess["name"] for guess in items] for cell, items in misses.items()}


def _board_rows(board, correct, misses):
    return [
        {
            "label": row["label"],
            "cells": [
                {
                    "index": index,
                    "column": column["label"],
                    "answer": correct.get(index),
                    "miss_count": len(misses.get(index, ())),
                }
                for index, column in enumerate(board.columns, start=row_index * GRID_WIDTH)
            ],
        }
        for row_index, row in enumerate(board.rows)
    ]


def _share_results(day, correct, attempts, score, penalty, *, infinite=False):
    squares = []
    for index in range(GUESS_LIMIT):
        answer = correct.get(index)
        if answer is None:
            squares.append("⬜ —")
        elif answer["score"] == 0:
            squares.append("⬜ 0")
        else:
            squares.append(f"{answer['tier']['emoji']} {answer['score']}")
    solved = sum(answer["score"] > 0 for answer in correct.values())
    rows = [" | ".join(squares[start:start + GRID_WIDTH]) for start in range(0, GUESS_LIMIT, GRID_WIDTH)]
    return "\n".join([
        f"APDA Immaculate Grid · {'Infinite mode' if infinite else day.isoformat()}",
        *rows,
        f"{solved}/9 solved · {score} points",
        f"{attempts} guesses · {penalty} penalty points",
    ])


def _correct_answers(board, guesses):
    return {
        cell: {**item, "tier": rarity_tier(item["score"], max(board.answers[cell].values(), default=None))}
        for cell, item in solved_guesses(guesses).items()
    }


@never_cache
@login_required
@require_GET
def grid(request):
    day = game_date()
    incognito_enabled = bool(request.user.grid_incognito_key)
    try:
        board = daily_board(day)
    except NoCompatibleBoard as exc:
        logger.warning("%s", exc)
        return render(request, "immaculate_grid/grid.html", {"day": day, "incognito_enabled": incognito_enabled}, status=503)
    play = ImmaculateGridPlay.objects.filter(board=board, user=request.user).first()
    guesses = play.guesses if play else []
    today, week, week_days = rankings(day, request.user.pk)
    return render(request, "immaculate_grid/grid.html", {
        **_grid_context(board, guesses),
        "incognito_enabled": incognito_enabled,
        "today_leaders": today[:3],
        "week_leaders": week[:3],
        "week_days": week_days,
    })


@never_cache
@login_required
@require_POST
def incognito(request):
    enabled = request.POST.get("incognito")
    if enabled not in ("on", "off"):
        return HttpResponseBadRequest()
    user = User.objects.filter(pk=request.user.pk)
    if enabled == "on":
        user.filter(grid_incognito_key__isnull=True).update(grid_incognito_key=uuid4().hex)
    else:
        user.update(grid_incognito_key=None)
    return redirect(GRID_URL)


def _grid_context(board, guesses, *, infinite=False):
    correct = _correct_answers(board, guesses)
    misses = _misses_by_cell(guesses)
    breakdown = score_breakdown(guesses)
    finished = len(correct) == GUESS_LIMIT
    given_up = sum(item["score"] == 0 for item in correct.values())
    return {
        "day": board.date,
        "board_id": board.pk,
        "columns": board.columns,
        "rows": _board_rows(board, correct, misses),
        "miss_names": _miss_names(misses),
        "solved": len(correct) - given_up,
        "given_up": given_up,
        "moves": len(guesses),
        "finished": finished,
        **breakdown,
        "share_results": _share_results(
            board.date, correct, breakdown["attempts"], breakdown["score"], breakdown["penalty"], infinite=infinite,
        ),
        "rarity_tiers": RARITY_TIERS,
        "latest_guess": guesses[-1] if guesses else None,
        "can_view_boards": finished,
        "infinite": infinite,
    }


def _practice_board(request):
    state = request.session.get(PRACTICE_SESSION_KEY)
    if not state:
        return None
    data = state["board"]
    return ImmaculateGridBoard(**{**data, "date": date.fromisoformat(data["date"])})


@never_cache
@login_required
@require_http_methods(["GET", "POST"])
def infinite_grid(request):
    day = game_date()
    board = _practice_board(request)
    if request.method == "POST":
        board_id = uuid4().int
        try:
            board = build_board(day, load_catalog(day), (), seed=board_id)
            if not clues_visible(board):
                raise NoCompatibleBoard("Practice board clues are unavailable.")
        except NoCompatibleBoard as exc:
            logger.warning("%s", exc)
            return render(request, "immaculate_grid/grid.html", {"day": day, "infinite": True}, status=503)
        request.session[PRACTICE_SESSION_KEY] = {
            "board": {
                "id": board_id, "date": day.isoformat(), "rows": board.rows, "columns": board.columns,
                "answers": board.answers, "aliases": board.aliases, "clue_memberships": board.clue_memberships,
            },
            "guesses": [],
        }
        return redirect(INFINITE_URL)

    if board is None or not clues_visible(board):
        return render(request, "immaculate_grid/grid.html", {"day": day, "infinite": True})
    state = request.session[PRACTICE_SESSION_KEY]
    context = _grid_context(board, state["guesses"], infinite=True)
    saved = _save_infinite(request.user, state)
    if saved:
        context["share_url"] = request.build_absolute_uri(reverse(
            "core:immaculate_grid_infinite_result", args=[saved.share_key],
        ))
        context["share_results"] += "\n" + context["share_url"]
    return render(request, "immaculate_grid/grid.html", context)


@never_cache
@login_required
@require_GET
def leaderboard(request):
    day = game_date()
    today, week, week_days = rankings(day, request.user.pk)
    play = ImmaculateGridPlay.objects.filter(
        board__date=day, board__replaced_at__isnull=True, user=request.user,
    ).only("guesses").first()
    totals, averages = career_rankings(day, request.user.pk)
    return render(request, "immaculate_grid/leaderboard.html", {
        "day": day, "today_leaders": today, "week_leaders": week, "week_days": week_days,
        "all_time_leaders": all_time_rankings(day, request.user.pk),
        "career_total_leaders": totals, "career_average_leaders": averages,
        "infinite_leaders": infinite_rankings(request.user.pk),
        "can_view_boards": bool(play and len(solved_guesses(play.guesses)) == GUESS_LIMIT),
    })


@never_cache
@login_required
@require_GET
def player_board(request, player_key):
    today = game_date()
    try:
        day = date.fromisoformat(request.GET.get("day", today.isoformat()))
    except ValueError as exc:
        raise Http404("This grid is unavailable.") from exc
    if not week_start(today) <= day <= today:
        raise Http404("This grid is outside the current week.")
    board = get_object_or_404(ImmaculateGridBoard, date=day, replaced_at__isnull=True)
    if not clues_visible(board):
        raise Http404("This grid is unavailable.")
    if day == today:
        viewer = ImmaculateGridPlay.objects.filter(board=board, user=request.user).only("guesses").first()
        if viewer is None or len(solved_guesses(viewer.guesses)) != GUESS_LIMIT:
            return HttpResponseForbidden("Finish all nine squares on today's board to view other players' boards.")
    player = Q(user__grid_incognito_key=player_key)
    if player_key.isascii() and player_key.isdecimal() and len(player_key) <= 19:
        player |= Q(user_id=int(player_key), user__grid_incognito_key__isnull=True)
    play = get_object_or_404(ImmaculateGridPlay.objects.select_related("user"), player, board=board)
    if not play.guesses:
        return redirect("core:immaculate_grid_leaderboard")
    own_board = play.user_id == request.user.pk
    context = _grid_context(board, play.guesses)
    if not own_board:
        context["miss_names"] = None
    return render(request, "immaculate_grid/player_board.html", {
        **context, "player_name": player_name(play.user), "read_only": True, "own_board": own_board,
    })


def _miss_review(board, guesses, cell):
    row, column = divmod(cell, GRID_WIDTH)
    clues = (board.rows[row], board.columns[column])
    memberships = board.clue_memberships
    approximate = not memberships and bool(guesses)
    thresholds = [threshold_for_clue(clue["key"]) for clue in clues]
    topics = {
        threshold[0] for clue, threshold in zip(clues, thresholds)
        if threshold and (
            approximate or any(guess["person"] not in memberships.get(clue["key"], ()) for guess in guesses)
        )
    }
    catalog = None
    if approximate or topics:
        catalog = load_catalog(board.date, progress_topics=topics, review_guesses=None if approximate else guesses)
    if approximate:
        memberships = {clue["key"]: catalog.clues[clue["key"]].people
                       for clue in clues if clue["key"] in catalog.clues}
    people = [memberships.get(clue["key"]) for clue in clues]
    misses = []
    for guess in guesses:
        person = guess["person"]
        current_person = catalog.aliases.get(guess.get("debater_id"), person) if catalog else person
        identity = current_person if approximate else person
        matches = [identity in members if members is not None else None for members in people]
        miss = {"name": guess["name"], "matches": matches}
        if topics:
            details = [
                shortfall(catalog.progress, threshold, current_person) if matched is False else None
                for matched, threshold in zip(matches, thresholds)
            ]
            if any(details):
                miss["details"] = details
        misses.append(miss)
    return {
        "misses": misses,
        "clues": [clue["label"] for clue in clues],
        "approximate": approximate,
    }


@never_cache
@login_required
@require_GET
def answers(request):
    form = AnswerReviewForm(request.GET)
    if not form.is_valid():
        return JsonResponse({"error": "Choose a grid and a square."}, status=400)
    data = form.cleaned_data
    if request.GET.get("mode") == "infinite":
        board = _practice_board(request)
        if board is None or board.pk != data["board"] or board.date != data["day"]:
            return JsonResponse({"error": "This grid is unavailable."}, status=404)
        guesses = request.session[PRACTICE_SESSION_KEY]["guesses"]
    else:
        board = ImmaculateGridBoard.objects.filter(
            date=data["day"], pk=data["board"], replaced_at__isnull=True,
        ).first()
        if board is None:
            return JsonResponse({"error": "This grid is unavailable."}, status=404)
        play = ImmaculateGridPlay.objects.filter(board=board, user=request.user).first()
        guesses = play.guesses if play else []
    if len(solved_guesses(guesses)) != GUESS_LIMIT:
        return JsonResponse({"error": "Finish all nine squares to view valid answers."}, status=403)
    if not clues_visible(board):
        return JsonResponse({"error": "This grid is unavailable."}, status=503)

    cell = form.cleaned_data["cell"]
    scores = board.answers[cell]
    square_best = max(scores.values(), default=None)
    profiles = _answer_profiles(board, scores).select_related("school").order_by("pk")
    seen = set()
    options = []
    for profile in profiles:
        person = board.aliases[str(profile.pk)]
        identity = person_key(profile.pk, profile.alias_group_id)
        if identity in seen:
            continue
        seen.add(identity)
        options.append({
            "name": profile.name,
            "school": profile.school.name if profile.school else "",
            "score": scores[person],
            "tier": rarity_tier(scores[person], square_best),
        })
    options.sort(key=lambda option: (-option["score"], option["name"].casefold()))
    return JsonResponse({
        "answers": options,
        **_miss_review(board, _misses_by_cell(guesses).get(cell, ()), cell),
    })


@never_cache
@login_required
@require_GET
def search(request):
    query = " ".join(request.GET.get("q", "").split())[:80]
    if len(query) < 2:
        return JsonResponse({"results": []})
    candidates = Debater.objects.select_related("school").alias(
        full_name=Trim(Concat("first_name", Value(" "), "last_name"))
    )
    for word in query.split():
        candidates = candidates.filter(full_name__icontains=word)
    candidates = candidates.order_by(
        Case(
            When(full_name__iexact=query, then=Value(0)),
            When(full_name__istartswith=query, then=Value(1)),
            default=Value(2),
        ),
        Lower("full_name"), "pk",
    )
    results = []
    seen = set()
    for debater in candidates.iterator(chunk_size=32):
        person = person_key(debater.pk, debater.alias_group_id)
        if person in seen:
            continue
        seen.add(person)
        results.append({
            "id": debater.pk, "person": person, "name": debater.name,
            "school": debater.school.name if debater.school else "",
        })
        if len(results) == 12:
            break
    return JsonResponse({"results": results})


def _guess_issue(guesses, attempts, cell, people, profile_ids):
    if len(guesses) != attempts:
        return "Your grid was updated. Choose a square to continue."
    for item in guesses:
        if item["cell"] == cell and item["score"] is not None:
            return "That square is already solved."
        same_person = item["person"] in people or item.get("debater_id") in profile_ids
        if same_person and (item["score"] is not None or item["cell"] == cell):
            return "You’ve already used that debater."
    return None


@never_cache
@login_required
@require_POST
def guess(request):
    form = GuessForm(request.POST)
    if not form.is_valid():
        messages.error(request, "Choose a square and select a debater from the search results.")
        return redirect(GRID_URL)

    day = game_date()
    data = form.cleaned_data
    if data["day"] != day:
        messages.info(request, "A new daily grid is ready.")
        return redirect(GRID_URL)
    board = ImmaculateGridBoard.objects.filter(
        date=day, pk=data["board"], replaced_at__isnull=True,
    ).first()
    if board is None or not clues_visible(board):
        messages.info(request, "This grid has changed. Choose a square on the latest board.")
        return redirect(GRID_URL)
    play, _ = ImmaculateGridPlay.objects.get_or_create(board=board, user=request.user)
    issue, item = _evaluate_guess(board, play.guesses, data)
    if issue:
        messages.info(request, issue)
        return redirect(GRID_URL)
    if day != game_date():
        messages.info(request, "A new daily grid is ready.")
        return redirect(GRID_URL)
    if not ImmaculateGridPlay.objects.filter(pk=play.pk, guesses=play.guesses).update(
        guesses=[*play.guesses, item]
    ):
        messages.info(request, "Your grid was updated. Choose a square to continue.")
    return redirect(GRID_URL)


def _answer_profiles(board, scores):
    return Debater.objects.filter(pk__in=[int(pk) for pk, person in board.aliases.items() if person in scores])


def _give_up(board, guesses, data):
    cell = data["cell"]
    issue = _guess_issue(guesses, data["attempts"], cell, set(), set())
    if issue:
        return issue, None
    scores = board.answers[cell]
    profile = min(_answer_profiles(board, scores).only("first_name", "last_name"),
                  key=lambda profile: (scores[board.aliases[str(profile.pk)]], profile.pk), default=None)
    if profile is None:
        return "There is no available answer to reveal for that square.", None
    return None, {"cell": cell, "person": board.aliases[str(profile.pk)], "debater_id": profile.pk,
                  "name": profile.name, "score": 0}


def _evaluate_guess(board, guesses, data):
    if data["give_up"] == "1":
        return _give_up(board, guesses, data)
    debater = data["debater"]
    person = board.aliases.get(str(debater.pk)) or person_key(debater.pk, debater.alias_group_id)
    profile_ids = load_linked_debater_ids([debater.pk]) if debater.alias_group_id else {debater.pk}
    people = {f"d{pk}" for pk in profile_ids} | {person_key(debater.pk, debater.alias_group_id)}
    people.update(board.aliases[str(pk)] for pk in profile_ids if str(pk) in board.aliases)
    cell = data["cell"]
    issue = _guess_issue(guesses, data["attempts"], cell, people, profile_ids)
    return issue, {
        "cell": cell, "person": person, "debater_id": debater.pk,
        "name": debater.name, "score": board.answers[cell].get(person),
    }


@never_cache
@login_required
@require_POST
def infinite_guess(request):
    form = GuessForm(request.POST)
    if not form.is_valid():
        messages.error(request, "Choose a square and select a debater from the search results.")
        return redirect(INFINITE_URL)

    board = _practice_board(request)
    data = form.cleaned_data
    if board is None or board.pk != data["board"] or board.date != data["day"] or not clues_visible(board):
        messages.info(request, "This grid has changed. Choose a square on the current board.")
        return redirect(INFINITE_URL)

    state = request.session[PRACTICE_SESSION_KEY]
    issue, item = _evaluate_guess(board, state["guesses"], data)
    if issue:
        messages.info(request, issue)
    else:
        state = {**state, "guesses": [*state["guesses"], item]}
        _save_infinite(request.user, state)
        request.session[PRACTICE_SESSION_KEY] = state
    return redirect(INFINITE_URL)


def _save_infinite(user, state):
    if len(solved_guesses(state["guesses"])) != GUESS_LIMIT:
        return None
    saved, _ = ImmaculateGridInfinitePlay.objects.get_or_create(
        share_key=f'{int(state["board"]["id"]):032x}',
        defaults={"user": user, "board": state["board"], "guesses": state["guesses"]},
    )
    return saved


@never_cache
@require_GET
def infinite_result(request, share_key):
    play = get_object_or_404(ImmaculateGridInfinitePlay.objects.select_related("user"), share_key=share_key)
    if len(solved_guesses(play.guesses)) != GUESS_LIMIT:
        raise Http404("This grid is unavailable.")
    board = ImmaculateGridBoard(**{**play.board, "date": date.fromisoformat(play.board["date"])})
    if not clues_visible(board):
        raise Http404("This grid is unavailable.")
    return render(request, "immaculate_grid/player_board.html", {
        **_grid_context(board, play.guesses, infinite=True),
        "player_name": player_name(play.user), "read_only": True, "own_board": False,
    })
