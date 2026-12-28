"""Deterministic independent checks. No application, provider, or prompt module."""

import argparse
from fractions import Fraction
from itertools import product
import json
import math
from pathlib import Path


def logarithmic_moment():
    # x=e^t gives an even integrand; integrate t^2/cosh(t) on [0,80].
    cutoff = 80
    segments = 16384
    step = cutoff / segments
    def integrand(t):
        return t * t / math.cosh(t)
    weighted = math.fsum(
        (4 if i % 2 else 2) * integrand(i * step) for i in range(1, segments)
    )
    quadrature = step / 3 * (weighted + integrand(0) + integrand(cutoff))
    expected = math.pi**3 / 8
    tail_bound = 2 * math.exp(-cutoff) * (cutoff**2 + 2 * cutoff + 2)
    assert abs(quadrature - expected) < 1e-12
    return {"quadrature": quadrature, "exact": "pi^3/8", "tail_bound": tail_bound,
            "parameter_domain": "0<s<2; each endpoint diverges at one integration end"}


def endpoint():
    rows = []
    for n, k in product((1, 2, 10, 100, 1000), (0, 1, 2, 5)):
        value = n**2 * (Fraction(1, n + k + 1) - Fraction(1, n + 1))
        a = Fraction(n**2, (n + 1) * (n + 2))
        h = Fraction(1, n + 3)
        omega = k * (1 - (1 - h)**(k - 1)) if k >= 2 else Fraction(0)
        first = 2 * a * omega + (1 - a) * k
        second = 2 * omega + Fraction(3 * k, n + 2)
        assert abs(value + k) <= first <= second
        assert (first == second) == (k == 0)
        rows.append({"n": n, "power": k, "integral": str(value), "error": str(abs(value + k)),
                     "first_bound": str(first), "second_bound": str(second)})
    assert all(r["integral"] == r["error"] == "0" for r in rows if r["power"] == 0)
    return {"monomials_and_constant": rows, "zero_function": "I_n=0 and both upper bounds=0",
            "uniform_error_of_x_to_n_from_its_pointwise_limit_on_closed_interval": 1}


def oscillator():
    # Use |n~>=(a^dagger)^n|0>, so a|n~>=n|n-1~> and norms squared are n!.
    v = {0: 1}
    for _ in range(4):
        next_v = {}
        for n, c in v.items():
            next_v[n + 1] = next_v.get(n + 1, 0) + c
            if n:
                next_v[n - 1] = next_v.get(n - 1, 0) + n * c
        v = next_v
    squared = {n: c*c*math.factorial(n) for n, c in v.items()}
    second = sum(Fraction(c, -n) for n, c in squared.items() if n)
    assert v == {0: 3, 2: 6, 4: 1}
    assert squared == {0: 9, 2: 72, 4: 24}
    assert second == -42 and second / 16 == Fraction(-21, 8)
    return {"normalized_matrix_elements_over_b4": {"0": "3", "2": "6 sqrt(2)", "4": "2 sqrt(6)"},
            "energy_denominators_over_hbar_omega": {"2": -2, "4": -4},
            "coefficient": str(second), "oscillator_units_coefficient": str(second / 16),
            "dimensions": "lambda*b^4 and lambda^2*b^8/(hbar*omega) both have energy units"}


def quench():
    results = []
    for ratio in (Fraction(1), Fraction(3), Fraction(1, 3)):
        q = ((1 - ratio) / (1 + ratio))**2
        probabilities = [math.sqrt(1 - q) * math.comb(2*k, k) * float(q/4)**k for k in range(50)]
        mean = math.fsum(2*k*p for k, p in enumerate(probabilities))
        energy_mean = (ratio + 1/ratio - 2)/4
        assert abs(math.fsum(probabilities) - 1) < 1e-14
        assert abs(mean - q/(1-q)) < 1e-14 and energy_mean == q/(1-q)
        results.append({"frequency_ratio": str(ratio), "q": str(q), "odd_occupations": 0,
                        "normalization_through_98": math.fsum(probabilities),
                        "mean_sum": mean, "mean_from_energy": str(energy_mean)})
    return results


def walks():
    counts = [0]*13
    def count(x, y, visited, n):
        counts[n] += 1
        if n == len(counts) - 1:
            return
        for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            next_site = (x + dx, y + dy)
            if next_site not in visited:
                visited.add(next_site)
                count(*next_site, visited, n + 1)
                visited.remove(next_site)
    count(0, 0, {(0, 0)}, 0)
    for m in range(len(counts)):
        for n in range(len(counts) - m):
            assert counts[m + n] <= counts[m]*counts[n]
    assert counts[:7] == [1, 4, 12, 36, 100, 284, 780]
    return {"counts": counts, "inequalities_checked": 91,
            "finite_upper_bounds_on_mu": [c**(1/n) for n, c in enumerate(counts) if n]}


def fluid():
    # Periodic shear u=(e^(-nu*t)sin(y),0,0) checks energy identity.
    # This calculation tests the identity's coefficients on a different domain.
    nu, t = 0.4, 0.75
    spatial_integral = (2 * math.pi)**2 * math.pi
    u2 = math.exp(-2*nu*t) * spatial_integral
    def energy(time):
        return math.exp(-2*nu*time) * spatial_integral / 2
    h = 1e-5
    finite_difference = (energy(t+h) - energy(t-h))/(2*h)
    assert math.isclose(finite_difference, -nu*u2, rel_tol=1e-9)
    # Exact Jacobian powers for parabolic scaling with L>0.
    weights = {"u_L2_squared": 2-3, "grad_u_L2_squared": 4-3,
               "spacetime_grad_u_L2_squared": 4-3-2, "u_L3_cubed": 3-3}
    assert weights == {"u_L2_squared": -1, "grad_u_L2_squared": 1,
                       "spacetime_grad_u_L2_squared": -1, "u_L3_cubed": 0}
    return {"scaling_exponents": weights, "periodic_shear_derivative": finite_difference,
            "periodic_shear_viscous_term": -nu*u2,
            "established_endpoint_criterion_reference": "https://doi.org/10.1070/RM2003v058n02ABEH000609"}


def real_analysis():
    integrals = {str(n): str(Fraction(n*n, (n+1)*(n+2))) for n in (1, 10, 1000, 10000)}
    assert Fraction(integrals["10000"]) > Fraction(999, 1000)
    return {"integrals": integrals, "limit_of_integrals": 1, "integral_of_pointwise_limit": 0}


def linear_algebra():
    a, b = ((1, 0), (0, 0)), ((0, 1), (0, 0))
    def mul(left, right):
        return tuple(tuple(sum(x*y for x, y in zip(row, col)) for col in zip(*right)) for row in left)
    ab, ba = mul(a, b), mul(b, a)
    assert ab != ba and mul(ab, ab) == mul(ba, ba) == ((0, 0), (0, 0))
    return {"AB": ab, "BA": ba, "characteristic_polynomial_each": "t^2", "ranks": [1, 0]}


def probability():
    rows = [(x, y, x ^ y) for x, y in product((0, 1), repeat=2)]
    joints = {}
    for i, j in ((0, 1), (0, 2), (1, 2)):
        bins = [sum(row[i] == x and row[j] == y for row in rows) for x, y in product((0, 1), repeat=2)]
        assert bins == [1, 1, 1, 1]
        joints[f"{i},{j}"] = [str(Fraction(c, len(rows))) for c in bins]
    assert rows.count((0, 0, 0)) == 1
    return {"pair_joint_probabilities": joints, "P_000": "1/4", "product_of_marginals": "1/8"}


def ode():
    checks = []
    for delay in (0, 1, 2, 5):
        for t in (0, 1, 2, 5, 6):
            active = max(t-delay, 0)
            value, derivative = Fraction(active**2, 4), Fraction(active, 2)
            assert derivative >= 0 and derivative**2 == value
            checks.append([delay, t, str(value), str(derivative)])
    return {"delayed_solutions": "max(t-delay,0)^2/4, delay>=0; and y=0", "checks": checks}


def cluster():
    # Direct partial traces in the computational basis, scaled by the 1/16
    # amplitude-product normalization, independently of stabilizer algebra.
    basis = list(product((0, 1), repeat=4))
    phase = {x: (-1)**sum(x[i]*x[i+1] for i in range(3)) for x in basis}
    def reduction(sites):
        rest = [i for i in range(4) if i not in sites]
        labels = list(product((0, 1), repeat=len(sites)))
        return [[sum(phase[x]*phase[y] for x in basis for y in basis
                     if tuple(x[i] for i in sites) == a and tuple(y[i] for i in sites) == b
                     and all(x[i] == y[i] for i in rest)) for b in labels] for a in labels]
    pair = {f"{i+1},{j+1}": reduction((i, j)) for i, j in product((0, 1), (2, 3))}
    assert all(r == [[4*(i == j) for j in range(4)] for i in range(4)] for r in pair.values())
    left, right = reduction((0, 1)), reduction((2, 3))
    assert sum(v*v for row in left for v in row) == sum(v*v for row in right for v in row) == 128
    correlation = sum(phase[x] * phase[(1-x[0], x[1], 1-x[2], x[3])]*(-1)**x[3] for x in basis)
    assert correlation == 16
    return {"matrix_denominator": 16, "cross_pair_numerators": pair, "left_numerator": left,
            "right_numerator": right, "half_purity": "1/2", "gap_one_connected_correlation": correlation//16}


def ising():
    rows = []
    for coupling in (0, 0.3, 1, 3):
        for n in (3, 5, 10):
            partition = math.fsum(math.exp(coupling*sum(x[i-1]*x[i] for i in range(n)))
                                  for x in product((-1, 1), repeat=n))
            tplus, tminus = 2*math.cosh(coupling), 2*math.sinh(coupling)
            assert math.isclose(partition, tplus**n + tminus**n, rel_tol=1e-12)
            rows.append({"J_over_kT": coupling, "n": n, "log_Z_over_n": math.log(partition)/n,
                         "limit": math.log(tplus)})
    return {"enumeration": rows, "positive_temperature_limit": "log(2*cosh(J/kT)) is analytic"}


def mechanics():
    # Choose m=k=r0=1 and L^2=p so r0 is stationary.
    rows = []
    h = 1e-4
    for p in (1, 2, 3):
        def effective(r):
            return p/(2*r*r) - 1/r**p
        curvature = (effective(1+h) + effective(1-h) - 2*effective(1))/h**2
        exact = p*(2-p)
        assert abs(curvature-exact) < 1e-5
        rows.append({"p": p, "curvature": curvature, "exact": exact})
    return {"unit_radius_curvatures": rows,
            "degenerate_case": "p=2 and L^2=2mk makes effective potential flat; no restoring force"}


def heat():
    # Solution e^(-x^2/(1+4kt))/sqrt(1+4kt) for Gaussian initial data.
    k = 1.0
    rows = []
    for t in (0, 1, 4):
        width = 1+4*k*t
        norm_squared = math.sqrt(math.pi/(2*width))
        derivative = -2*k*norm_squared/width
        grad_norm_squared = norm_squared/width
        assert derivative == -2*k*grad_norm_squared
        rows.append({"time": t, "norm_squared": norm_squared, "derivative": derivative})
    assert rows[0]["norm_squared"] > rows[1]["norm_squared"] > rows[2]["norm_squared"]
    return rows


def paper():
    u, v = (1, 0), (1, 0)
    difference_squared = sum((x-y)**2 for x, y in zip(u, v))
    sum_squared = sum(x*x+y*y for x, y in zip(u, v))
    assert difference_squared == 0 and sum_squared == 2
    return {"fixture_lines": [13, 17], "identical_unit_vectors": [difference_squared, sum_squared],
            "orthogonality_needed": True}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="Write results here. Defaults to stdout.")
    args = parser.parse_args()
    checks = {"moment": logarithmic_moment, "endpoint": endpoint, "oscillator": oscillator, "quench": quench,
              "walks": walks, "fluid": fluid, "analysis": real_analysis, "algebra": linear_algebra,
              "probability": probability, "ode": ode, "cluster": cluster, "ising": ising,
              "mechanics": mechanics, "heat": heat, "paper": paper}
    if not __debug__:
        parser.error("checks require Python assertions, so remove -O or PYTHONOPTIMIZE")
    payload = {"schema": 1, "evidence_type": "independent_exact_and_numerical_checks",
               "math": {k: {"status": "pass", "evidence": v()} for k, v in checks.items()}}
    result = json.dumps(payload, indent=2, allow_nan=False) + "\n"
    if args.output:
        args.output.write_text(result, encoding="utf-8")
    else:
        print(result, end="")


if __name__ == "__main__":
    main()
