from datetime import date, timedelta
from unittest.mock import patch

from django.test import TestCase
from django.urls import reverse
from django.utils import timezone

from core.models import (
    Debater, DebaterAliasGroup, ImmaculateGridBoard, ImmaculateGridHiddenDebater,
    ImmaculateGridInfinitePlay, ImmaculateGridPlay, QualPoints, Round, School, SOTY, SpeakerResult, Team, TeamResult, TOTY, Tournament, User,
)
from core.utils.immaculate_grid.catalog import Catalog, Clue, load_catalog, person_key, rarity_score
from core.utils.immaculate_grid.boards import daily_board
from core.utils.merge import merge_debaters


class ImmaculateGridTests(TestCase):
    day = date(2026, 11, 18)

    @classmethod
    def setUpTestData(cls):
        cls.player = User.objects.create_user("solver")
        cls.other = User.objects.create_user("another-solver")
        cls.alias_group = DebaterAliasGroup.objects.create()
        cls.answer = Debater.objects.create(first_name="Avery", last_name="Answer", alias_group=cls.alias_group)
        cls.alias = Debater.objects.create(first_name="Avery", last_name="Other", alias_group=cls.alias_group)
        cls.miss = Debater.objects.create(first_name="Wrong", last_name="Guess")
        cls.identity = person_key(cls.answer.pk, cls.answer.alias_group_id)
        cls.board = ImmaculateGridBoard.objects.create(
            date=cls.day,
            rows=[{"key": f"row{i}", "label": f"Row {i}"} for i in range(3)],
            columns=[{"key": f"column{i}", "label": f"Column {i}"} for i in range(3)],
            answers=[{cls.identity: 60} for _ in range(9)],
            aliases={str(cls.answer.pk): cls.identity, str(cls.alias.pk): cls.identity},
        )

    def setUp(self):
        self.grid_url = reverse("core:immaculate_grid")
        self.guess_url = reverse("core:immaculate_grid_guess")
        self.search_url = reverse("core:immaculate_grid_search")
        self.answers_url = reverse("core:immaculate_grid_answers")
        clock = patch("core.views.immaculate_grid_views.game_date", return_value=self.day)
        self.clock = clock.start()
        self.addCleanup(clock.stop)

    def _guess(self, debater, cell, attempts, day=None, board=None):
        return self.client.post(self.guess_url, {
            "day": day or self.day,
            "board": (board or self.board).pk,
            "cell": cell,
            "attempts": attempts,
            "debater": debater.pk,
        })

    def _progress(self):
        return ImmaculateGridPlay.objects.get(user=self.player, board=self.board).guesses

    def _finish_grid(self):
        self.client.force_login(self.player)
        people = [self.answer, self.miss, *Debater.objects.bulk_create([
            Debater(first_name="Review", last_name=str(index)) for index in range(7)
        ])]
        scores = (60, 100, 90, 89, 75, 74, 50, 49, 1)
        answers = {}
        for person, score in zip(people, scores):
            key = person_key(person.pk, person.alias_group_id)
            self.board.aliases[str(person.pk)] = key
            answers[key] = score
        self.board.answers = [answers.copy() for _ in range(9)]
        self.board.save(update_fields=["answers", "aliases"])
        for cell, person in enumerate(people):
            self._guess(person, cell, cell)
        return people

    def test_give_up_reveals_the_lowest_scoring_answer_and_freezes_the_square(self):
        self.client.force_login(self.player)
        common = Debater.objects.create(first_name="Common", last_name="Answer")
        key = f"d{common.pk}"
        self.board.aliases[str(common.pk)] = key
        self.board.answers[0][key] = 20
        self.board.save(update_fields=["answers", "aliases"])
        data = {"day": self.day, "board": self.board.pk, "cell": 0, "attempts": 0, "give_up": "1"}
        self.assertContains(self.client.get(self.grid_url), 'form="immaculate-give-up"', count=9)
        self.client.post(self.guess_url, data)
        self.client.post(self.guess_url, data)
        self._guess(self.answer, 0, 1)
        self._guess(self.answer, 1, 1)
        assert [(item["name"], item["score"]) for item in self._progress()] == [
            (common.name, 0), (self.answer.name, 60),
        ]
        response = self.client.get(self.grid_url)
        self.assertContains(response, "Given up · 0 pts")
        self.assertContains(response, 'form="immaculate-give-up"', count=7)
        assert response.context["given_up"] == response.context["solved"] == response.context["attempts"] == 1
        assert response.context["moves"] == 2
        assert response.context["score"] == response.context["best"] == response.context["worst"] == 60
        assert response.context["penalty"] == 0

    def test_grid_search_and_guesses_require_login(self):
        assert self.client.get(self.grid_url).status_code == 302
        assert self.client.get(self.search_url, {"q": "Avery"}).status_code == 302
        assert self.client.get(self.answers_url, {"day": self.day, "board": self.board.pk, "cell": 0}).status_code == 302
        assert self._guess(self.answer, 0, 0).status_code == 302
        assert not ImmaculateGridPlay.objects.exists()

    def test_incorrect_guesses_cost_attempts_and_correct_guesses_lock_the_name_and_cell(self):
        self.client.force_login(self.player)
        self._guess(self.miss, 0, 0)
        self._guess(self.answer, 0, 1)
        self._guess(self.alias, 1, 2)
        self._guess(self.miss, 0, 2)
        self._guess(self.miss, 1, 1)  # Submission from an older tab.
        assert [(item["cell"], item["score"]) for item in self._progress()] == [(0, None), (0, 60)]
        response = self.client.get(self.grid_url)
        self.assertContains(response, "Avery Answer")
        self.assertContains(response, "60 pts")
        self.assertContains(response, "Immaculate Grid (Beta)")
        self.assertContains(response, '<span class="immaculate-beta">Beta</span>', html=True)
        assert response.context["attempts"] == 2
        assert response.context["score"] == 55
        assert response.context["penalty"] == 5
        assert response.context["solved"] == 1

    def test_daily_progress_is_per_account_and_old_board_forms_expire(self):
        self.client.force_login(self.player)
        for cell in range(9):
            self._guess(self.miss, cell, cell)
        self._guess(self.answer, 0, 8)
        assert len(self._progress()) == 9
        response = self.client.get(self.grid_url)
        assert not response.context["finished"]
        self.assertContains(response, 'data-cell="0"')
        self._guess(self.answer, 0, 9)
        assert len(self._progress()) == 10
        response = self.client.get(self.grid_url)
        assert response.context["rarity"] == 60
        assert response.context["penalty"] == 45
        assert response.context["score"] == 15
        self._guess(self.alias, 1, 10)
        assert len(self._progress()) == 10

        self.clock.return_value = self.day + timedelta(days=1)
        self._guess(self.answer, 0, 0)
        assert ImmaculateGridPlay.objects.count() == 1

        self.clock.return_value = self.day
        self.client.force_login(self.other)
        self._guess(self.answer, 0, 0)
        assert ImmaculateGridPlay.objects.count() == 2

    def test_saved_games_charge_for_each_miss_and_allow_correct_guesses_after_nine(self):
        previous = [
            {"cell": 0, "person": f"d{index}", "name": "Previous guess", "score": None}
            for index in range(1000, 1009)
        ]
        ImmaculateGridPlay.objects.create(board=self.board, user=self.player, guesses=previous)
        self.client.force_login(self.player)
        self._guess(self.miss, 1, 9)
        self._guess(self.answer, 0, 10)
        response = self.client.get(self.grid_url)
        assert len(self._progress()) == 11
        assert response.context["score"] == 10
        assert response.context["penalty"] == 50

    def test_share_results_gives_square_scores_and_hides_guessed_names(self):
        self.client.force_login(self.player)
        self._guess(self.answer, 0, 0)
        self._guess(self.miss, 1, 1)
        response = self.client.get(self.grid_url)
        share = response.context["share_results"]
        assert "2026-11-18" in share
        assert "🟪 60 | ⬜ — | ⬜ —\n⬜ — | ⬜ — | ⬜ —\n⬜ — | ⬜ — | ⬜ —" in share
        assert "1/9 solved · 55 points" in share
        assert "2 guesses · 5 penalty points" in share
        assert self.answer.name not in share and self.miss.name not in share
        self.assertContains(response, f'data-play-url="{self.grid_url}"')

    def test_finished_grid_remains_shareable(self):
        guesses = [
            {"cell": cell, "person": f"d{1000 + cell}", "name": "Private answer", "score": cell + 1}
            for cell in range(9)
        ]
        ImmaculateGridPlay.objects.create(board=self.board, user=self.player, guesses=guesses)
        self.client.force_login(self.player)
        response = self.client.get(self.grid_url)
        assert response.context["finished"]
        self.assertContains(response, "You solved every square!")
        self.assertContains(response, "Copy results")
        self.assertNotContains(response, 'id="immaculate-guess"')
        assert "Private answer" not in response.context["share_results"]
        self._guess(self.answer, 0, 9)
        assert len(self._progress()) == 9

    def test_search_matches_ben_koch_when_extending_a_partial_name(self):
        ben = Debater.objects.create(first_name="Ben", last_name="Koch")
        for index in range(13):
            Debater.objects.create(first_name=f"Abel Ben {index}", last_name="Koch")
        self.client.force_login(self.player)
        for query in ("Ben Koc", "Ben Koch", "  Ben\u00a0Koch  "):
            results = self.client.get(self.search_url, {"q": query}).json()["results"]
            assert results[0]["id"] == ben.pk

    def test_saved_board_refresh_skips_generation_and_loading_answer_maps(self):
        original = (self.board.rows, self.board.columns, self.board.answers, self.board.aliases)
        with patch("core.utils.immaculate_grid.boards.load_catalog", side_effect=AssertionError), \
                patch("core.utils.immaculate_grid.boards.build_board", side_effect=AssertionError):
            with self.assertNumQueries(2):
                first = daily_board(self.day)
                second = daily_board(self.day)
            assert first.pk == second.pk == self.board.pk
            assert first.get_deferred_fields() == {"answers", "aliases", "replaced_at", "clue_memberships"}
            self.client.force_login(self.player)
            assert self.client.get(self.grid_url).status_code == 200
        self.board.refresh_from_db()
        assert (self.board.rows, self.board.columns, self.board.answers, self.board.aliases) == original

    def test_answer_review_requires_the_current_account_to_finish(self):
        self.client.force_login(self.player)
        request = {"day": self.day, "board": self.board.pk, "cell": 0}
        assert self.client.get(self.answers_url, request).status_code == 403
        self._guess(self.answer, 0, 0)
        response = self.client.get(self.answers_url, request)
        assert response.status_code == 403 and "answers" not in response.json()
        self._guess(self.miss, 1, 1)
        grid = self.client.get(self.grid_url)
        assert grid.context["miss_names"] == {1: [self.miss.name]}
        assert grid.context["rows"][0]["cells"][1]["miss_count"] == 1
        assert "matches" not in response.json()
        assert self.client.get(self.answers_url, {"day": self.day, "board": self.board.pk, "cell": 9}).status_code == 400
        ImmaculateGridPlay.objects.filter(board=self.board, user=self.player).delete()
        self._finish_grid()
        self.client.force_login(self.other)
        assert self.client.get(self.answers_url, request).status_code == 403

    def test_completed_answer_review_uses_frozen_scores_and_deduplicates_linked_profiles(self):
        people = self._finish_grid()
        ImmaculateGridHiddenDebater.objects.create(debater=self.alias)
        with patch("core.utils.immaculate_grid.boards.load_catalog", side_effect=AssertionError):
            response = self.client.get(self.answers_url, {"day": self.day, "board": self.board.pk, "cell": 0})
        assert response.status_code == 200
        options = response.json()["answers"]
        assert len(options) == 9
        assert options[0]["score"] == 100 and options[0]["tier"]["emoji"] == "🌌"
        assert next(option for option in options if option["name"] == people[0].name)["score"] == 60
        self.clock.return_value = self.day + timedelta(days=1)
        assert self.client.get(self.answers_url, {"day": self.day, "board": self.board.pk, "cell": 0}).status_code == 200

    def test_copied_results_include_each_answers_rarity_color(self):
        self._finish_grid()
        response = self.client.get(self.grid_url)
        text = response.context["share_results"]
        for fragment in ("🟪 60", "🌌 100", "🟧 89", "🟦 49", "🟩 1"):
            assert fragment in text
        self.assertContains(response, "View valid answers")
        self.assertContains(response, "immaculate-rarity-galaxy")

    def test_completed_review_uses_both_published_clues_for_own_misses(self):
        self._finish_grid()
        play = ImmaculateGridPlay.objects.get(user=self.player, board=self.board)
        misses = [
            {"cell": 0, "person": "d101", "name": "Row only", "score": None},
            {"cell": 0, "person": "d102", "name": "Column only", "score": None},
            {"cell": 1, "person": "d103", "name": "Different square", "score": None},
        ]
        play.guesses = misses + play.guesses
        play.save(update_fields=["guesses"])
        self.board.clue_memberships = {"row0": ["d101"], "column0": ["d102"]}
        self.board.save(update_fields=["clue_memberships"])
        lookup = {"day": self.day, "board": self.board.pk, "cell": 0}
        with patch("core.views.immaculate_grid_views.load_catalog", side_effect=AssertionError):
            data = self.client.get(self.answers_url, lookup).json()
        assert data["clues"] == ["Row 0", "Column 0"]
        assert data["misses"] == [
            {"name": "Row only", "matches": [True, False]},
            {"name": "Column only", "matches": [False, True]},
        ]
        assert data["approximate"] is False
        self.board.clue_memberships = {}
        self.board.save(update_fields=["clue_memberships"])
        catalog = Catalog({}, {"row0": Clue("row0", "Row 0", "row0", people={"d101"})})
        with patch("core.views.immaculate_grid_views.load_catalog", return_value=catalog):
            legacy = self.client.get(self.answers_url, lookup).json()
        assert legacy["approximate"] is True
        assert legacy["misses"][0]["matches"] == [True, None]
        self.client.force_login(self.other)
        assert self.client.get(self.answers_url, lookup).status_code == 403

    def test_answer_review_explains_shortfalls_using_profile_hidden_results(self):
        self._finish_grid()
        host = School.objects.create(name="Near Miss Host")
        older, recent, hidden, future = [
            Tournament.objects.create(host=host, date=day, season=season)
            for day, season in (
                (date(2024, 10, 1), "2024"), (date(2025, 10, 1), "2025"),
                (date(2023, 10, 1), "2023"), (self.day + timedelta(days=1), "2026"),
            )
        ]
        team = Team.objects.create(name="Quarterfinalist")
        team.debaters.add(self.alias)
        TeamResult.objects.create(tournament=older, team=team, place=8)
        TeamResult.objects.create(tournament=recent, team=team, place=5)
        TeamResult.objects.create(tournament=future, team=team, place=1)
        redacted = TeamResult.objects.create(tournament=hidden, team=team, place=1)
        redacted.hidden_from_debaters.add(self.alias)
        SpeakerResult.objects.create(tournament=older, debater=self.answer, place=8)
        SpeakerResult.objects.create(tournament=recent, debater=self.alias, place=9)
        SpeakerResult.objects.create(tournament=hidden, debater=self.alias, place=1, hidden_from_profile=True)
        SpeakerResult.objects.create(tournament=future, debater=self.answer, place=1)

        placement = f"host:{host.pk}:4"
        seasons = "speaks_seasons:4"
        person = self.identity
        self.board.rows[0] = {"key": placement, "label": "Semis or better at Near Miss Host"}
        self.board.columns[0] = {"key": seasons, "label": "Varsity speaker awards in 4+ seasons"}
        self.board.clue_memberships = {placement: [], seasons: []}
        self.board.save(update_fields=["rows", "columns", "clue_memberships"])
        play = ImmaculateGridPlay.objects.get(user=self.player, board=self.board)
        play.guesses = [{
            "cell": 0, "person": person, "name": self.alias.name,
            "debater_id": self.alias.pk, "score": None,
        }, {
            "cell": 0, "person": f"d{self.miss.pk}", "name": self.miss.name,
            "debater_id": self.miss.pk, "score": None,
        }, *play.guesses]
        play.save(update_fields=["guesses"])

        lookup = {"day": self.day, "board": self.board.pk, "cell": 0}
        data = self.client.get(self.answers_url, lookup).json()
        assert data["misses"] == [
            {
                "name": self.alias.name,
                "matches": [False, False],
                "details": [None, "Varsity speaker awards in 3 seasons"],
            },
            {"name": self.miss.name, "matches": [False, False]},
        ]

        self.board.clue_memberships[placement] = [person]
        self.board.save(update_fields=["clue_memberships"])
        first_miss = self.client.get(self.answers_url, lookup).json()["misses"][0]
        assert first_miss["matches"] == [True, False]
        assert first_miss["details"] == [None, "Varsity speaker awards in 3 seasons"]

    def test_square_best_below_fifty_shares_rare_label_in_grid_and_answer_review(self):
        self._finish_grid()
        play = ImmaculateGridPlay.objects.get(board=self.board, user=self.player)
        self.board.answers[0] = {self.identity: 35}
        self.board.save(update_fields=["answers"])
        play.guesses[0]["score"] = 35
        play.save(update_fields=["guesses"])
        response = self.client.get(self.grid_url)
        self.assertContains(response, "Rare · 35 pts")
        assert "🟪 35" in response.context["share_results"]
        review = self.client.get(self.answers_url, {"board": self.board.pk, "day": self.day, "cell": 0})
        assert review.json()["answers"][0]["tier"]["key"] == "rare"

    def test_leaderboard_previews_top_three_and_sums_only_this_weeks_active_boards(self):
        leaderboard_url = reverse("core:immaculate_grid_leaderboard")
        monday = self.day - timedelta(days=self.day.weekday())
        tuesday = monday + timedelta(days=1)
        previous, this_week, midweek = [
            ImmaculateGridBoard.objects.create(date=day, rows=[], columns=[], answers=[])
            for day in (monday - timedelta(days=1), monday, tuesday)
        ]
        archived = ImmaculateGridBoard.objects.create(
            date=self.day, rows=[], columns=[], answers=[], replaced_at=self.player.date_joined,
        )
        for index in range(4):
            user = User.objects.create_user(f"leader-{index}", first_name=f"Leaderboard {index}")
            ImmaculateGridPlay.objects.create(board=self.board, user=user, guesses=[{"cell": 0, "score": 50 + index}])
        ImmaculateGridPlay.objects.create(board=midweek, user=user, guesses=[{"cell": 0, "score": None}])
        for board, score in ((previous, 500), (this_week, 70), (archived, 500), (self.board, 20)):
            guesses = [{"cell": 0, "score": score}]
            if board == self.board:
                guesses = [{"cell": 0, "score": 13}, {"cell": 1, "score": 7}]
                guesses.extend({"cell": 2, "name": "Missed answer", "score": None} for _ in range(8))
            ImmaculateGridPlay.objects.create(board=board, user=self.player, guesses=guesses)

        self.client.force_login(self.player)
        preview = self.client.get(self.grid_url)
        assert [row["score"] for row in preview.context["today_leaders"]] == [53, 52, 51]
        assert preview.context["week_leaders"][0]["score"] == 52
        full = self.client.get(leaderboard_url)
        assert len(full.context["today_leaders"]) == 5
        you = full.context["today_leaders"][-1]
        assert you["is_viewer"] and you["rank"] == 5 and you["score"] == -20
        assert (you["attempts"], you["penalty"], you["best"], you["worst"]) == (10, 40, 13, 7)
        assert full.context["week_days"] == [monday, tuesday, self.day]
        leader, runner_up = full.context["week_leaders"][:2]
        assert [(day, play["score"] if play else None) for day, play in leader["daily_scores"]] == [
            (monday, None), (tuesday, None), (self.day, 52),
        ]
        assert [(day, play["score"] if play else None) for day, play in runner_up["daily_scores"]] == [
            (monday, None), (tuesday, None), (self.day, 51),
        ]
        self.assertContains(full, "Incomplete")
        self.assertContains(full, 'class="table-primary"')
        self.assertContains(full, '<th scope="col" class="text-right">Worst square</th>', html=True)
        self.assertContains(full, f"?day={monday.isoformat()}")
        self.assertContains(full, f"?day={tuesday.isoformat()}")
        self.assertContains(full, "-5 points. View Leaderboard 3’s grid")
        self.assertNotContains(full, f"?day={self.day.isoformat()}")
        self.assertNotContains(full, f"?day={previous.date.isoformat()}")

    def test_viewing_other_players_board_requires_solving_todays_grid(self):
        other_board = reverse("core:immaculate_grid_player_board", args=(self.other.pk,))
        ImmaculateGridPlay.objects.create(board=self.board, user=self.other, guesses=[
            {"cell": 0, "name": "Public correct answer", "score": 60},
            {"cell": 1, "name": "Private missed guess", "score": None},
        ])
        assert self.client.get(other_board).status_code == 302
        self.client.force_login(self.player)
        assert self.client.get(other_board).status_code == 403
        assert self.client.get(other_board, {"day": self.day}).status_code == 403
        self._finish_grid()
        grid = self.client.get(self.grid_url)
        self.assertContains(grid, other_board)
        self.assertContains(grid, f"{other_board}?day={self.day.isoformat()}")
        response = self.client.get(other_board)
        self.assertContains(response, "Public correct answer")
        self.assertNotContains(response, "Private missed guess")
        self.assertContains(response, "1 incorrect")
        self.assertNotContains(response, "immaculate-miss-names")
        self.assertNotContains(response, "data-cell=")

    def test_incognito_preserves_scores_and_answers_without_exposing_the_player(self):
        setting_url = reverse("core:immaculate_grid_incognito")
        leaderboard_url = reverse("core:immaculate_grid_leaderboard")
        public_url = reverse("core:immaculate_grid_player_board", args=(self.other.pk,))
        self._finish_grid()
        ImmaculateGridPlay.objects.create(board=self.board, user=self.other, guesses=[
            {"cell": cell, "name": "Public correct answer", "score": 10} for cell in range(9)
        ])

        self.client.force_login(self.other)
        self.assertRedirects(self.client.post(setting_url, {"incognito": "on"}), self.grid_url)
        self.other.refresh_from_db()
        key = self.other.grid_incognito_key
        anonymous_url = reverse("core:immaculate_grid_player_board", args=(key,))
        self.client.post(setting_url, {"incognito": "on"})
        self.other.refresh_from_db()
        assert self.other.grid_incognito_key == key

        self.client.force_login(self.player)
        leaderboard = self.client.get(leaderboard_url)
        self.assertNotContains(leaderboard, self.other.username)
        self.assertNotContains(leaderboard, public_url)
        self.assertContains(leaderboard, anonymous_url)
        self.assertContains(leaderboard, "Complete")
        anonymous = leaderboard.context["today_leaders"][1]
        assert (anonymous["name"], anonymous["score"], anonymous["finished"]) == ("Incognito", 90, True)
        assert leaderboard.context["all_time_leaders"][1]["name"] == "Incognito"
        self.assertContains(self.client.get(anonymous_url), "Public correct answer")
        assert self.client.get(public_url).status_code == 404

        self.client.force_login(self.other)
        self.assertRedirects(self.client.post(setting_url, {"incognito": "off"}), self.grid_url)
        self.client.force_login(self.player)
        assert self.client.get(anonymous_url).status_code == 404
        self.assertContains(self.client.get(public_url), self.other.username)

    def test_past_player_boards_require_login_and_stay_within_current_week(self):
        url = reverse("core:immaculate_grid_player_board", args=(self.other.pk,))
        yesterday = self.day - timedelta(days=1)
        previous_sunday = self.day - timedelta(days=self.day.weekday() + 1)
        tomorrow = self.day + timedelta(days=1)
        for day in (yesterday, previous_sunday, tomorrow):
            board = ImmaculateGridBoard.objects.create(
                date=day, rows=self.board.rows, columns=self.board.columns, answers=self.board.answers,
            )
            ImmaculateGridPlay.objects.create(board=board, user=self.other, guesses=[
                {"cell": 0, "name": "Past correct answer", "score": 60},
                {"cell": 1, "name": "Past missed guess", "score": None},
            ])

        assert self.client.get(url, {"day": yesterday}).status_code == 302
        self.client.force_login(self.player)
        response = self.client.get(url, {"day": yesterday})
        self.assertContains(response, "Past correct answer")
        self.assertNotContains(response, "Past missed guess")
        self.assertContains(response, "Best square 60 · Worst square 60")
        for invalid in (previous_sunday, tomorrow, "2026-02-30"):
            assert self.client.get(url, {"day": invalid}).status_code == 404
        self.client.force_login(self.other)
        own = self.client.get(url, {"day": yesterday})
        self.assertContains(own, "Past missed guess")
        self.assertContains(own, "Guess history")

    def test_hidden_debaters_remain_searchable_and_scorable(self):
        self.client.force_login(self.player)
        ImmaculateGridHiddenDebater.objects.create(debater=self.alias)
        names = {item["name"] for item in self.client.get(self.search_url, {"q": "Avery"}).json()["results"]}
        assert names == {"Avery Answer"}
        alias_result = self.client.get(self.search_url, {"q": "Avery Other"}).json()["results"]
        assert len(alias_result) == 1 and alias_result[0]["person"] == self.identity
        self._guess(self.answer, 0, 0)
        assert self._progress()[0]["score"] == 60

    def test_linked_search_profiles_share_one_person_and_do_not_use_up_result_slots(self):
        Debater.objects.bulk_create([
            Debater(first_name="Avery", last_name=f"Alias {index}", alias_group=self.alias_group)
            for index in range(15)
        ] + [
            Debater(first_name="Avery", last_name=f"Separate {index}") for index in range(14)
        ])
        self.client.force_login(self.player)
        results = self.client.get(self.search_url, {"q": "Avery"}).json()["results"]
        assert len(results) == 12
        assert len({result["person"] for result in results}) == 12
        first = self.client.get(self.search_url, {"q": "Avery Answer"}).json()["results"][0]
        alternate = self.client.get(self.search_url, {"q": "Avery Other"}).json()["results"][0]
        assert first["person"] == alternate["person"] == self.identity

    def test_profiles_linked_after_publication_cannot_solve_two_squares(self):
        first_key, alternate_key = f"d{self.answer.pk}", f"d{self.alias.pk}"
        self.board.aliases = {str(self.answer.pk): first_key, str(self.alias.pk): alternate_key}
        self.board.answers = [{first_key: 60, alternate_key: 60} for _ in range(9)]
        self.board.save(update_fields=["answers", "aliases"])
        original = (self.board.answers, self.board.aliases)
        self.client.force_login(self.player)
        self._guess(self.answer, 0, 0)
        self._guess(self.alias, 1, 1)
        assert len(self._progress()) == 1 and self._progress()[0]["score"] == 60
        self.board.refresh_from_db()
        assert (self.board.answers, self.board.aliases) == original

    def test_same_answer_cannot_fill_two_squares_or_add_a_penalty(self):
        self.client.force_login(self.player)
        self._guess(self.answer, 0, 0)
        response = self._guess(self.answer, 1, 1)
        assert len(self._progress()) == 1
        self.assertContains(self.client.get(response.url), "You’ve already used that debater.")

    def test_scoring_combines_linked_career_spans_and_season_points(self):
        first_school = School.objects.create(name="First school")
        second_school = School.objects.create(name="Second school")
        self.answer.first_season, self.answer.latest_season, self.answer.school = "2021", "2023", first_school
        self.alias.first_season, self.alias.latest_season, self.alias.school = "2023", "2025", second_school
        self.answer.save()
        self.alias.save()
        SOTY.objects.create(debater=self.answer, season="2023", place=2, points=100)
        SOTY.objects.create(debater=self.alias, season="2023", place=2, points=100)
        QualPoints.objects.create(debater=self.answer, season="2023", points=25)
        QualPoints.objects.create(debater=self.alias, season="2023", points=30)
        QualPoints.objects.create(debater=self.alias, season="2025", points=20)
        QualPoints.objects.create(debater=self.alias, season="2027", points=500)
        team = Team.objects.create(name="Ranked team")
        team.debaters.add(self.answer)
        TOTY.objects.create(team=team, season="2023", place=3, points=500)
        catalog = load_catalog(self.day)
        assert catalog.rarity[self.identity] == rarity_score(1, 150, 9, career_span=4)
        assert catalog.clues["SOTY:10"].frequency(self.identity) == 1
        assert catalog.clues["TOTY:10"].frequency(self.identity) == 1
        assert catalog.clues[f"school:{first_school.pk}"].people == {self.identity}
        assert catalog.clues[f"school:{second_school.pk}"].people == {self.identity}

    def test_hidden_partner_replaces_todays_board_and_keeps_old_progress_separate(self):
        self._finish_grid()
        old_progress = self._progress()
        self.board.rows[0].update(label="Partnered with Avery Answer", subject=self.identity)
        self.board.save(update_fields=["rows"])
        self.assertContains(self.client.get(self.grid_url), "Partnered with Avery Answer")
        ImmaculateGridHiddenDebater.objects.create(debater=self.alias)
        replacement = ImmaculateGridBoard(
            date=self.day,
            rows=[{"key": "new", "label": "Replacement clue"}, *self.board.rows[1:]],
            columns=self.board.columns,
            answers=self.board.answers,
            aliases=self.board.aliases,
        )
        with patch("core.utils.immaculate_grid.boards.build_board", return_value=replacement) as build:
            response = self.client.get(self.grid_url)
            assert response.context["board_id"] == replacement.pk
            assert response.context["attempts"] == 0
            self.assertContains(response, "Replacement clue")
            self.assertNotContains(response, "Partnered with Avery Answer")
            assert self.client.get(self.grid_url).context["board_id"] == replacement.pk
            build.assert_called_once()

        self.board.refresh_from_db()
        assert self.board.replaced_at is not None
        assert self._progress() == old_progress
        # A second player still has a tab open with zero guesses on the old board.
        self.client.force_login(self.other)
        self._guess(self.answer, 0, 0)
        assert not ImmaculateGridPlay.objects.filter(user=self.other).exists()
        self._guess(self.answer, 0, 0, board=replacement)
        assert ImmaculateGridPlay.objects.get(user=self.other, board=replacement).guesses[0]["score"] == 60

        self.client.force_login(self.player)
        for board, status in ((self.board, 404), (replacement, 403)):
            response = self.client.get(self.answers_url, {"day": self.day, "board": board.pk, "cell": 0})
            assert response.status_code == status

    def test_hidden_clue_remains_private_when_no_replacement_is_possible(self):
        self.board.rows[0].update(label="Partnered with Avery Answer", subject=self.identity)
        self.board.save(update_fields=["rows"])
        self.client.force_login(self.player)
        self._guess(self.answer, 0, 0)
        ImmaculateGridHiddenDebater.objects.create(debater=self.alias)

        # The small test database has no compatible replacement board.
        response = self.client.get(self.grid_url)
        self.assertNotContains(response, "Avery Answer", status_code=503)
        self.board.refresh_from_db()
        assert self.board.replaced_at is None
        assert self._progress()[0]["score"] == 60

    def test_catalog_uses_dated_results_and_linked_profiles_without_naming_hidden_people(self):
        school = School.objects.create(name="Fixture University")
        self.answer.school = school
        self.answer.save(update_fields=["school"])
        tournament = Tournament.objects.create(
            name="Fixture Nationals", host=school, date=date(2025, 4, 25), season="2024",
            qual_type=Tournament.NATIONALS,
        )
        team = Team.objects.create(name="Fixture Team")
        team.debaters.add(self.answer, self.miss)
        result = TeamResult.objects.create(tournament=tournament, team=team, place=1)
        result.hidden_from_debaters.add(self.answer)
        SpeakerResult.objects.create(tournament=tournament, debater=self.alias, place=1, hidden_from_profile=True)
        SOTY.objects.create(debater=self.alias, season="2024", place=8, points=12)

        catalog = load_catalog(self.day)
        assert catalog.clues[f"school:{school.pk}"].people == {self.identity}
        assert catalog.recent_people == {self.identity, f"d{self.miss.pk}"}
        assert catalog.clues[f"host:{school.pk}:1"].people == {self.identity, f"d{self.miss.pk}"}
        assert catalog.clues["top_speaker"].people == {self.identity}
        assert catalog.clues["event:Nationals:1"].people == {self.identity, f"d{self.miss.pk}"}
        assert catalog.clues["event:Nationals:8"].label == "Quarters or better at Nationals"
        assert catalog.clues[f"host:{school.pk}:8"].label == "Quarters or better at a tournament hosted by Fixture University"
        assert catalog.clues[f"partner:{self.identity}"].people == {f"d{self.miss.pk}"}
        assert f"partner:{self.identity}" not in load_catalog(date(2029, 4, 26)).clues

        ImmaculateGridHiddenDebater.objects.create(debater=self.alias)
        catalog = load_catalog(self.day)
        assert f"partner:{self.identity}" not in catalog.clues
        assert self.identity in catalog.clues["SOTY:10"].people

    def test_host_clues_require_recent_results_and_accept_historical_answers(self):
        former = School.objects.create(name="Former Host")
        current = School.objects.create(name="Current Host")
        previous = Tournament.objects.create(host=former, date=date(2023, 3, 3), season="2022")
        historical = Tournament.objects.create(host=current, date=date(2020, 3, 1), season="2019")
        recent = Tournament.objects.create(host=current, date=date(2024, 10, 1), season="2024")
        Tournament.objects.create(host=former, date=date(2026, 11, 7), season="2026")
        SpeakerResult.objects.create(tournament=previous, debater=self.answer, place=1)
        SpeakerResult.objects.create(tournament=historical, debater=self.miss, place=1)
        SpeakerResult.objects.create(tournament=recent, debater=self.answer, place=1)

        catalog = load_catalog(self.day)
        assert catalog.recent_people == {self.identity}
        assert f"speaker:{former.pk}:5" not in catalog.clues
        assert catalog.clues[f"speaker:{current.pk}:5"].people == {self.identity, f"d{self.miss.pk}"}

    def test_novice_and_varsity_clue_requires_winning_speaker_in_both_divisions(self):
        host = School.objects.create(name="Dual Division Host")
        tournament = Tournament.objects.create(host=host, date=date(2025, 10, 1), season="2025")
        second_tournament = Tournament.objects.create(host=host, date=date(2025, 10, 8), season="2025")
        SpeakerResult.objects.create(
            tournament=tournament, debater=self.answer, place=1, type_of_place=SpeakerResult.NOVICE,
        )
        SpeakerResult.objects.create(
            tournament=tournament, debater=self.miss, place=2, type_of_place=SpeakerResult.NOVICE,
        )
        SpeakerResult.objects.create(tournament=second_tournament, debater=self.answer, place=1)
        SpeakerResult.objects.create(tournament=tournament, debater=self.miss, place=1)

        clue = load_catalog(self.day).clues["both_divisions"]
        assert clue.people == {self.identity}
        assert clue.label == "At least one novice top speak and at least one varsity top speak"
        assert clue.frequency(self.identity) == 2

    def test_partner_frequency_counts_distinct_tournaments_across_profiles_and_divisions(self):
        host = School.objects.create(name="Partner Host")
        self.answer.school = host
        self.answer.save(update_fields=["school"])
        first = Tournament.objects.create(host=host, date=date(2025, 10, 1), season="2025")
        second = Tournament.objects.create(host=host, date=date(2025, 10, 8), season="2025")
        team = Team.objects.create(name="First partnership")
        team.debaters.add(self.answer, self.miss)
        alias_team = Team.objects.create(name="Linked partnership")
        alias_team.debaters.add(self.alias, self.miss)
        TeamResult.objects.create(team=team, tournament=first, place=1)
        TeamResult.objects.create(team=team, tournament=first, place=1, type_of_place=TeamResult.NOVICE)
        TeamResult.objects.create(team=alias_team, tournament=first, place=2)
        TeamResult.objects.create(team=team, tournament=second, place=1)
        Debater.objects.filter(alias_group=self.alias_group).update(first_season="2025", latest_season="2025")
        SpeakerResult.objects.create(tournament=first, debater=self.alias, place=1)
        SOTY.objects.create(debater=self.answer, place=5, season="2025", points=20)
        catalog = load_catalog(self.day)
        assert catalog.clues[f"partner:{self.identity}"].frequency(f"d{self.miss.pk}") == 2
        assert catalog.clues[f"partner_school:{host.pk}"].people == {f"d{self.miss.pk}"}
        assert catalog.clues[f"partner_school:{host.pk}"].frequency(f"d{self.miss.pk}") == 2
        assert catalog.clues[f"school:{host.pk}"].frequency(self.identity) == 2
        assert catalog.rarity[self.identity] == rarity_score(1, 20, 10, attended_tournaments=2)

    def test_attendance_counts_nonplacing_and_public_round_only_entries(self):
        host = School.objects.create(name="Attendance Host")
        Debater.objects.filter(alias_group=self.alias_group).update(first_season="2025", latest_season="2025")
        team = Team.objects.create(name="Attending team")
        team.debaters.add(self.alias)
        other = Team.objects.create(name="Opponent")
        other.debaters.add(self.miss)
        placed, unplaced, round_only, hidden = [
            Tournament.objects.create(host=host, date=date(2025, 10, day), season="2025")
            for day in (1, 8, 15, 22)
        ]
        TeamResult.objects.create(team=team, tournament=placed, place=1)
        TeamResult.objects.create(team=team, tournament=unplaced)
        blocked = TeamResult.objects.create(team=team, tournament=hidden)
        blocked.hidden_from_debaters.add(self.alias)
        for tournament in (placed, round_only, hidden):
            Round.objects.create(gov=team, opp=other, tournament=tournament, victor=Round.GOV)

        catalog = load_catalog(self.day)
        assert catalog.rarity[self.identity] == rarity_score(1, 0, 8, attended_tournaments=4)
        assert catalog.clues["attendance_semester:3"].people == {self.identity}
        assert "attendance_semester:5" not in catalog.clues

    def test_name_clues_use_initials_from_the_same_linked_profile(self):
        Debater.objects.create(first_name="Émile", last_name="Evans", alias_group=self.alias_group)
        catalog = load_catalog(self.day)
        assert catalog.clues["first_initial:E"].people == {self.identity}
        assert catalog.clues["last_initial:E"].people == {self.identity}
        assert catalog.clues["last_initial:O"].people == {self.identity}
        assert catalog.clues["matching_initials"].people == {self.identity}

    def test_multi_host_clue_counts_varsity_semifinals_at_distinct_hosts_in_one_season(self):
        hosts = [School.objects.create(name=f"Placement Host {i}") for i in range(3)]
        qualifying = Team.objects.create(name="Qualifying Team")
        qualifying.debaters.add(self.answer)
        other = Team.objects.create(name="Other Team")
        other.debaters.add(self.miss)
        for i, host in enumerate(hosts):
            tournament = Tournament.objects.create(host=host, date=date(2025, 10, i + 1), season="2025")
            TeamResult.objects.create(tournament=tournament, team=qualifying, place=3)
            TeamResult.objects.create(tournament=tournament, team=other, place=4 if i < 2 else 5)
        earlier = Tournament.objects.create(host=hosts[2], date=date(2024, 10, 1), season="2024")
        TeamResult.objects.create(tournament=earlier, team=other, place=3)

        assert load_catalog(self.day).clues["placed_hosts:3"].people == {self.identity}

    def test_hidden_debater_flag_survives_profile_merge(self):
        ImmaculateGridHiddenDebater.objects.create(debater=self.alias)
        merge_debaters(self.answer, self.alias)
        assert ImmaculateGridHiddenDebater.objects.filter(debater=self.answer).exists()

    def test_infinite_grid_keeps_daily_progress_and_rankings_separate(self):
        self.client.force_login(self.player)
        self._guess(self.answer, 0, 0)
        grid_url = reverse("core:immaculate_grid_infinite")
        guess_url = reverse("core:immaculate_grid_infinite_guess")
        self.assertContains(self.client.get(grid_url), "Play random board")

        people = [self.answer, *Debater.objects.bulk_create([
            Debater(first_name="Practice", last_name=str(index)) for index in range(8)
        ])]
        aliases = {str(person.pk): person_key(person.pk, person.alias_group_id) for person in people}
        practice = ImmaculateGridBoard(
            date=self.day, rows=self.board.rows, columns=self.board.columns, aliases=aliases,
            answers=[{key: 100 for key in aliases.values()} for _ in range(9)],
        )
        with (
            patch("core.views.immaculate_grid_views.load_catalog"),
            patch("core.views.immaculate_grid_views.build_board", return_value=practice) as build,
        ):
            response = self.client.post(grid_url, follow=True)
            board_id = response.context["board_id"]
            self.assertContains(response, f'value="{board_id}"')
            self.assertContains(response, "Infinite mode · Complete a grid to rank")
            review = {"day": self.day, "board": board_id, "cell": 0, "mode": "infinite"}
            assert self.client.get(self.answers_url, review).status_code == 403
            for cell, person in enumerate(people):
                self.client.post(guess_url, {
                    "day": self.day, "board": board_id, "cell": cell, "attempts": cell, "debater": person.pk,
                })
            completed = self.client.get(grid_url)
            assert completed.context["score"] == 900
            saved = ImmaculateGridInfinitePlay.objects.get()
            share_url = reverse("core:immaculate_grid_infinite_result", args=[saved.share_key])
            assert share_url in completed.context["share_results"]
            self.assertContains(completed, "Copy results and link")
            assert saved.guesses == self.client.session["immaculate_grid_practice"]["guesses"]
            assert self.client.get(grid_url).status_code == 200
            assert ImmaculateGridInfinitePlay.objects.count() == 1
            assert self.client.get(self.answers_url, review).status_code == 200
            assert ImmaculateGridBoard.objects.count() == ImmaculateGridPlay.objects.count() == 1
            assert len(self._progress()) == 1
            leaderboard = self.client.get(reverse("core:immaculate_grid_leaderboard"))
            assert not leaderboard.context["all_time_leaders"]
            assert leaderboard.context["infinite_leaders"][0]["score"] == 900
            assert leaderboard.context["career_total_leaders"][0]["score"] == 60
            assert leaderboard.context["career_average_leaders"][0]["score"] == 60
            assert leaderboard.context["today_leaders"][0]["score"] == 60
            assert leaderboard.context["week_leaders"][0]["score"] == 60

            response = self.client.post(grid_url, follow=True)
            assert response.context["board_id"] != board_id
            assert response.context["attempts"] == 0
            assert self.client.get(self.answers_url, review).status_code == 404
            assert build.call_args_list[0].kwargs["seed"] != build.call_args_list[1].kwargs["seed"]
            self.client.logout()
            shared = self.client.get(share_url)
            self.assertContains(shared, "900 total points")
            self.assertContains(shared, "Completed infinite grid")
            self.assertNotContains(shared, "data-review-cell")
            self.assertNotContains(shared, "immaculate-miss-names")
            User.objects.filter(pk=self.player.pk).update(grid_incognito_key="private-player")
            shared = self.client.get(share_url)
            self.assertContains(shared, "Incognito’s grid")
            self.assertNotContains(shared, "solver")

    def test_all_time_leaderboard_caps_completed_daily_scores_and_excludes_replacements(self):
        self.client.force_login(self.player)
        for index in range(11):
            board = ImmaculateGridBoard.objects.create(
                date=self.day - timedelta(days=index + 14), rows=[], columns=[], answers=[],
            )
            guesses = [{"cell": cell, "score": 100 - index} for cell in range(9)]
            if index == 0:
                guesses.insert(0, {"cell": 0, "score": None})
            ImmaculateGridPlay.objects.create(board=board, user=self.player, guesses=guesses)

        replaced = ImmaculateGridBoard.objects.create(
            date=self.day - timedelta(days=14), rows=[], columns=[], answers=[],
            replaced_at=timezone.now(),
        )
        ImmaculateGridPlay.objects.create(
            board=replaced, user=self.other, guesses=[{"cell": cell, "score": 100} for cell in range(9)],
        )
        ImmaculateGridPlay.objects.create(
            board=self.board, user=self.other, guesses=[{"cell": 0, "score": 100}],
        )
        response = self.client.get(reverse("core:immaculate_grid_leaderboard"))
        self.assertContains(response, "All-time top 10")
        leaders = response.context["all_time_leaders"]
        assert [entry["score"] for entry in leaders] == [895, *(900 - 9 * index for index in range(1, 10))]
        assert all(entry["is_viewer"] for entry in leaders)

    def test_career_rankings_use_daily_attempts_and_exclude_incognito_replacements_and_future(self):
        self.client.force_login(self.player)
        earlier = ImmaculateGridBoard.objects.create(
            date=self.day - timedelta(days=20), rows=[], columns=[], answers=[],
        )
        ImmaculateGridPlay.objects.create(board=earlier, user=self.player, guesses=[
            {"cell": 0, "score": 75}, {"cell": 1, "score": None},
        ])
        ImmaculateGridPlay.objects.create(board=self.board, user=self.player, guesses=[
            {"cell": 0, "score": 81},
        ])
        ImmaculateGridPlay.objects.create(board=self.board, user=self.other, guesses=[
            {"cell": 0, "score": 80},
        ])
        for delta, replaced in ((-3, timezone.now()), (1, None)):
            board = ImmaculateGridBoard.objects.create(
                date=self.day + timedelta(days=delta), rows=[], columns=[], answers=[], replaced_at=replaced,
            )
            ImmaculateGridPlay.objects.create(board=board, user=self.other, guesses=[{"cell": 0, "score": 900}])
        response = self.client.get(reverse("core:immaculate_grid_leaderboard"))
        assert [(entry["score"], entry["games"]) for entry in response.context["career_total_leaders"]] == [(151, 2), (80, 1)]
        assert [(entry["id"], entry["score"]) for entry in response.context["career_average_leaders"]] == [
            (self.other.pk, 80), (self.player.pk, 75.5),
        ]
        User.objects.filter(pk=self.other.pk).update(grid_incognito_key="hidden")
        response = self.client.get(reverse("core:immaculate_grid_leaderboard"))
        assert len(response.context["career_total_leaders"]) == len(response.context["career_average_leaders"]) == 1
        assert response.context["career_total_leaders"][0]["id"] == self.player.pk

    def test_infinite_leaderboard_only_contains_completed_games_and_ranks_penalties(self):
        self.client.force_login(self.player)
        from core.utils.immaculate_grid.leaderboard import infinite_rankings
        for index in range(12):
            guesses = [{"cell": cell, "score": 100 - index} for cell in range(9)]
            if index == 0:
                guesses += [{"cell": 0, "score": None}] * 3
            ImmaculateGridInfinitePlay.objects.create(
                share_key=f"{index:032x}", user=self.other, board={}, guesses=guesses,
            )
        incomplete = ImmaculateGridInfinitePlay.objects.create(
            share_key="f" * 32, user=self.player, board={"date": self.day.isoformat()}, guesses=[],
        )
        leaders = infinite_rankings(self.player.pk)
        assert len(leaders) == 10
        assert [entry["score"] for entry in leaders[:3]] == [891, 885, 882]
        assert self.client.get(reverse("core:immaculate_grid_infinite_result", args=[incomplete.share_key])).status_code == 404

    def test_infinite_grid_can_be_completed_entirely_by_giving_up(self):
        self.client.force_login(self.player)
        grid_url = reverse("core:immaculate_grid_infinite")
        guess_url = reverse("core:immaculate_grid_infinite_guess")
        with (patch("core.views.immaculate_grid_views.load_catalog"),
              patch("core.views.immaculate_grid_views.build_board", return_value=self.board)):
            self.client.post(grid_url)
        board_id = self.client.get(grid_url).context["board_id"]
        for cell in range(9):
            self.client.post(guess_url, {"day": self.day, "board": board_id, "cell": cell,
                                         "attempts": cell, "give_up": "1"})
        response = self.client.get(grid_url)
        assert response.context["finished"]
        assert response.context["given_up"] == 9
        assert response.context["score"] == response.context["solved"] == response.context["attempts"] == 0
        assert ImmaculateGridInfinitePlay.objects.count() == 1
        self.assertContains(response, "Copy results and link")
